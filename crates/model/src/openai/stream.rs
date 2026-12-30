use super::{
    OpenAi, Report, errors,
    sse::{Decoder, Frame},
    transport::Operation,
};
use ievolve_core::{BoxFut, Item, ModelError, ModelEvent, ModelRequest, ModelStream, Stop, Usage};
use reqwest::Response;
use std::time::Duration;
use tokio::{sync::mpsc, task::JoinHandle};

type Event = Result<ModelEvent, ModelError>;

struct Responses {
    events: mpsc::Receiver<Event>,
    task: JoinHandle<()>,
}

impl Drop for Responses {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ModelStream for Responses {
    fn next(&mut self) -> BoxFut<'_, Option<Event>> {
        Box::pin(self.events.recv())
    }
}

pub(super) fn start(provider: OpenAi, request: ModelRequest) -> Box<dyn ModelStream> {
    let (sender, events) = mpsc::channel(16);
    let task = tokio::spawn(async move {
        if let Err(error) = provider.generate(request, &sender).await {
            let _ = sender.send(Err(error)).await;
        }
    });
    Box::new(Responses { events, task })
}

struct Terminal {
    usage: Usage,
    stop: Stop,
    items: Vec<Item>,
    reason: Option<String>,
}

impl OpenAi {
    async fn generate(
        &self,
        mut request: ModelRequest,
        out: &mpsc::Sender<Event>,
    ) -> Result<(), ModelError> {
        let mut retries = 0;
        let mut raised = false;
        loop {
            let mut provisional = false;
            let result = match self.send(&Operation::Create(&request)).await {
                Ok(response) => consume(
                    response,
                    out,
                    &mut provisional,
                    matches!(self.access, super::Access::DeepSeek(_)),
                )
                .await
                .map_err(|e| (Some(200), e)),
                Err(error) => Err(error),
            };
            if provisional && !matches!(&result, Ok(end) if end.stop == Stop::Complete) {
                emit(out, ModelEvent::Discarded).await?;
            }
            let Terminal {
                usage,
                stop,
                items,
                reason,
            } = match result {
                Ok(end) => end,
                Err(error) => {
                    self.retry(error, &mut retries, true).await?;
                    continue;
                }
            };
            let usd_micros = self.prices.estimate(&request.model, &usage)?;
            (self.report)(Report::Usage {
                usage,
                usd_micros,
                stop,
            });
            match stop {
                Stop::OutputLimit if !raised && request.max_output_tokens < u32::MAX => {
                    request.max_output_tokens = request.max_output_tokens.saturating_mul(2);
                    raised = true;
                    (self.report)(Report::Retry {
                        reason: "Output limit reached. Discarding this reply and increasing the limit.",
                        delay: Duration::ZERO,
                        discard: true,
                    });
                    continue;
                }
                Stop::Filtered => (self.report)(Report::Filtered(
                    reason.unwrap_or_else(|| "content_filter".into()),
                )),
                Stop::Complete => {
                    for item in items {
                        emit(out, ModelEvent::Item(item)).await?;
                    }
                }
                Stop::OutputLimit => {}
            }
            return emit(out, ModelEvent::Finished { stop, usage }).await;
        }
    }
}

async fn emit(out: &mpsc::Sender<Event>, event: ModelEvent) -> Result<(), ModelError> {
    out.send(Ok(event))
        .await
        .map_err(|_| ModelError::Interrupted)
}

async fn consume(
    mut response: Response,
    out: &mpsc::Sender<Event>,
    provisional: &mut bool,
    private_reasoning: bool,
) -> Result<Terminal, ModelError> {
    let mut decoder = Decoder::default();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ModelError::Interrupted)?
    {
        for frame in decoder.push(&chunk)? {
            match frame {
                // DeepSeek streams raw reasoning, not a user-facing summary.
                Frame::Delta(ModelEvent::Thinking(_)) if private_reasoning => {}
                Frame::Delta(event) => {
                    *provisional = true;
                    emit(out, event).await?;
                }
                Frame::Failed { code } => {
                    return Err(errors::classify(200, &code, response.headers()));
                }
                Frame::Terminal {
                    usage,
                    stop,
                    items,
                    reason,
                } => {
                    return Ok(Terminal {
                        usage,
                        stop,
                        items,
                        reason,
                    });
                }
            }
        }
    }
    decoder.finish()?;
    Err(ModelError::Interrupted)
}
