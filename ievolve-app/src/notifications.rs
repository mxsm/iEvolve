//! Windows receives two plain text fields. No prompt, command, URL or action.
use crate::tray::Language;
use ievolve_runtime::desktop::{Notification, TaskEvent};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager, Runtime};

fn xml(event: &Notification, english: bool) -> String {
    let project = event
        .project
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let status = match (event.event, english) {
        (TaskEvent::Approval, true) => "Awaiting approval",
        (TaskEvent::Approval, false) => "等待审批",
        (TaskEvent::Finished, true) => "Task finished",
        (TaskEvent::Finished, false) => "任务已结束",
        (TaskEvent::Failed, true) => "Task failed",
        (TaskEvent::Failed, false) => "任务失败",
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{project}</text><text>{status}</text></binding></visual></toast>"#
    )
}

pub fn send<R: Runtime>(app: &AppHandle<R>, event: Notification) {
    let english = app.state::<Language>().english.load(Ordering::Acquire);
    let body = xml(&event, english);
    #[cfg(windows)]
    if toast(&app.config().identifier, &body).is_err() {
        // System policy can suppress a toast. The tray and the journal remain authoritative.
        eprintln!("Windows could not display the task notification");
    }
    #[cfg(not(windows))]
    let _ = body;
}

#[cfg(windows)]
fn toast(app_id: &str, body: &str) -> windows::core::Result<()> {
    use windows::{
        Data::Xml::Dom::XmlDocument,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
    };
    let document = XmlDocument::new()?;
    document.LoadXml(&body.into())?;
    let item = ToastNotification::CreateToastNotification(&document)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app_id.into())?;
    notifier.Show(&item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_name_cannot_add_notification_actions() {
        let event = Notification {
            project: "shop</text><action/><text>&".into(),
            event: TaskEvent::Approval,
        };
        let payload = xml(&event, true);
        assert_eq!(payload.matches("<text>").count(), 2);
        assert!(!payload.contains("<action"));
        assert!(payload.contains("Awaiting approval"));
        assert!(xml(&event, false).contains("等待审批"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_accepts_the_minimal_toast_without_sending_it() -> windows::core::Result<()> {
        use windows::{Data::Xml::Dom::XmlDocument, UI::Notifications::ToastNotification};
        for kind in [TaskEvent::Approval, TaskEvent::Finished, TaskEvent::Failed] {
            let body = xml(
                &Notification {
                    project: "shop".into(),
                    event: kind,
                },
                true,
            );
            let document = XmlDocument::new()?;
            document.LoadXml(&body.into())?;
            let item = ToastNotification::CreateToastNotification(&document)?;
            assert!(!item.Content()?.GetXml()?.to_string().contains("launch="));
        }
        Ok(())
    }
}
