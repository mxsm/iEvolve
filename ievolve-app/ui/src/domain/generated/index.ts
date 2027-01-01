// Generated from ievolve-runtime by the desktop_bindings test. Do not edit.

export type AccessChange = { "op": "skill", name: string, usage: Usage, } | { "op": "local" } | { "op": "selected", openai: boolean, search: boolean, domains: Array<string>, } | { "op": "unrestricted" } | { "op": "revokeProvider" } | { "op": "revokeDomain", domain: string, };

export type AccessData = { skills: Array<Skill>, directoryTokens: number, policy: Policy, connections: Array<Connection>, rules: Array<AccessRule>, };

export type AccessOperation = { "op": "usage", name: string, usage: Usage, } | { "op": "create", name: string, purpose: string, instructions: string, } | { "op": "policy", policy: Policy, } | { "op": "permit", host: string, agent: string, allow: boolean, };

export type AccessReview = { project: string, setDefault: boolean, filesOnly: boolean, };

export type AccessRule = { kind: AccessRuleKind, title: string, items: Array<string>, };

export type AccessRuleKind = "ok" | "ask" | "bad";

export type Action = { "type": "forgetProject", id: string, } | { "type": "setup" } & SetupOperation | { "type": "updates", project: string, op: UpdateStep, } | { "type": "chooseProject", } | { "type": "nativeConnection" } & ConnectionChange | { "type": "completeNativeSetup" } & CompleteNativeSetup | { "type": "reviewFiles", revision: string, project: string, setDefault: boolean, } | { "type": "finishSetup", revision: string, project: string | null, readOnly: boolean, setDefault?: boolean, } | { "type": "settings" } & SettingsOperation | { "type": "openPreview", project: string, port: number, sourceSession?: string, } | { "type": "citePreview", id: string, revision: string, text: string, } | { "type": "configure", revision: string, values: UserPreferences, } | { "type": "projectSetting", project: string, revision: string, change: ProjectSetting, } | { "type": "error" } & ErrorOperation | { "type": "takeOver", id: string, after: Sequence, mode: GrantMode, } | { "type": "recoverTask", id: string, after: Sequence, choice: TaskRemedy, } | { "type": "memory" } & MemoryOperation | { "type": "manageKnowledge", project: string, revision: string, change: KnowledgeChange, } | { "type": "manageTools", project: string, revision: string, change: ToolChange, } | { "type": "tools" } & ToolsOperation | { "type": "manageAccess", project: string, revision: string, change: AccessChange, } | { "type": "access" } & AccessOperation | { "type": "pack", name: string, enabled: boolean, } | { "type": "extra", decision: DeliveryDecision, } | { "type": "choose", who: string, } | { "type": "compare", project: string, text: string, executors: Array<ExecutorId>, selection: Selection, } | { "type": "selectResult", project: string, run: string, who: ExecutorId, } | { "type": "endComparison", project: string, run: string, } | { "type": "comment", id: string, file: number, line: number, text: string, token?: string, scene?: string, } | { "type": "mapChange", id: string, file: number, token: string, criterion: number | null, } | { "type": "resolve", id: string, choice: number, } | { "type": "start", text: string, pasted?: boolean, modelChoice?: ModelChoice, plan?: boolean, project: string, who: ExecutorId, mode: GrantMode, selection?: Selection, } | { "type": "message", id: string, text: string, queue: boolean, pasted?: boolean, modelChoice?: ModelChoice, after?: Sequence, } | { "type": "undo", id: string, message: number, after: Sequence, } | { "type": "queue", id: string, send: boolean, token?: string, } | { "type": "interrupt", id: string, } | { "type": "pauseRun", id: string, token: string, } | { "type": "resumeRun", id: string, token: string, } | { "type": "skipMemory", id: string, index: number, } | { "type": "answer", id: string, request: string, digest: string, text: string | null, } | { "type": "proceed", id: string, after: Sequence, } | { "type": "approve", id: string, request: string, digest: string, allow: boolean, };

export type ActionResult = { "kind": "done", session?: string, } | { "kind": "refused", reason: Refusal, } | { "kind": "stale" };

export type ApprovalFact = { label: string, value: string, code?: boolean, };

export type ApprovalRequest = { turn?: TurnReview, native?: NativeReview, access?: AccessReview, live?: boolean, id: string, digest: string, session: string, who: string, task: string, title: string, short: string,
/**
 * Facts computed by the host, separate from the model's claim.
 */
facts: Array<ApprovalFact>, claim: string, };

export type BlockedHost = { host: string, count: number, };

export type BrokenRun = { title: string, facts: Array<[string, string]>, ways: Array<RecoveryOption>, };

export type Candidate = { who: string, passed: number, total: number, approach: string, tradeoff: string, code: string, seconds: number, memoryGb: number, extra?: string, changed: string, cost: string, };

export type CarriedItem = { choice?: string, kind: CarriedKind, text: string, note: string, local?: boolean, };

export type CarriedKind = "mem" | "pack";

export type CheckEvidence = { criterion: Criterion, receipt?: Receipt, };

export type CheckOutcome = "passed" | "failed" | "notVerified";

export type CommandRun = { cmd: string, result: string, state: CommandState, };

export type CommandState = "ok" | "bad" | "now" | "idle";

export type Comparison = { name: string, question: string, limitSeconds: number, limitGb: number, candidates: Array<Candidate>, same: Array<string>, selected?: string, };

export type ComparisonArgs = { project: string, };

export type ComparisonChange = { path: string, before?: string, after: string, };

export type ComparisonPhase = "running" | "ready" | "applying" | "conflict" | "applied" | "insufficient" | "stopped";

export type ComparisonResult = { who: ExecutorId, session: string, verdict: CheckOutcome, passed: number, eligible: boolean, changes: Array<ComparisonChange>, requests: number, tokens?: string, };

export type ComparisonRun = { id: string, goal: string, phase: ComparisonPhase, executors: Array<ExecutorId>, criteria: Array<PreflightCriterion>, results: Array<ComparisonResult>, prompt?: ApprovalRequest, selected?: ExecutorId, };

export type ComparisonView = { executors: Array<ExecutorChoice>, criteria: Array<PreflightCriterion>, revision: string, run?: ComparisonRun, };

export type CompleteNativeSetup = { project: string, revision: string, preferences: string, provider: NativeProvider, };

export type ComposerArgs = { project: string, files: boolean, };

export type ComposerInfo = { branch: string | null, files: Array<string>, limited: boolean, };

export type Connection = { agentId?: string, agent: string, destination: string, host: string, count: number, status: ConnectionStatus, payload: string, vendor?: boolean, session?: string, blocked?: Array<BlockedHost>, };

export type ConnectionChange = { project: string, revision: string, provider: NativeProvider, op: ConnectionOperation, };

export type ConnectionOperation = "grant" | "revoke" | "import" | "replace" | "test" | "remove";

export type ConnectionStatus = "granted" | "revoked" | "blocked" | "pending";

export type Criterion = { name: string, from: string, how?: string, state: CriterionState, verification?: VerificationDetails, };

export type CriterionState = "ok" | "now" | "bad" | "idle";

export type DeletionConfirmation = true;

export type Delivery = { name: string, summary: string, minutes: number, items: Array<DeliveryItem>, extra: FileDiff, decision?: DeliveryDecision, };

export type DeliveryDecision = "keep" | "remove";

export type DeliveryEvidence = { id: string, checks: SessionChecks, criteria: Array<CheckEvidence>, verdict?: CheckOutcome, publication?: PublicationDetails, files: Array<FileSummary>, withheld: number, };

export type DeliveryItem = { name: string, from: string, note: string, proof: Array<Proof>, files: Array<FileDiff>, };

export type DiffArgs = { source?: FileVersion, file: number, token?: string, id: string, offset: number, limit: number, };

export type DiffLine = { n?: number, sign: DiffSign, text: string, note?: string, };

export type DiffSign = "" | "+" | "-";

export type Equipment = { revision: string, executors: Array<ExecutorChoice>, model: string, local: boolean, trial?: NativeTrial, exercise: string, servers: Array<ProjectService>, writable: boolean, };

export type ErrorChoice = { label: string, result: string, };

export type ErrorData = Array<ErrorNotice>;

export type ErrorId = "model" | "timeout" | "commands" | "terminal" | "conflict" | "preview" | "signature" | "disk";

export type ErrorNotice = { id: ErrorId, title: string, place: string, tone: ErrorTone, what: string, now: string, actions: Array<ErrorChoice>, result?: string, };

export type ErrorOperation = { id: string, index: number, };

export type ErrorTone = "bad" | "ask" | "warn" | "term";

export type EventMark = TrailKind | SecurityMark;

export type Executor = { id: string, name: string, status: string, version: string, work: string, environment: Array<string>, permitted: string, excluded: Array<string>, note?: string, level: ExecutorLevel, budgets: Array<ExecutorBudget>, update?: string, tested?: boolean, setup?: string, };

export type ExecutorBudget = { text: string, unknown?: boolean, };

export type ExecutorChoice = { id: ExecutorId, reason?: string, };

export type ExecutorId = "native" | "codex" | "dsh" | "pi" | "all";

export type ExecutorLevel = 1 | 2 | 3 | 4;

export type FileDiff = { lines: Array<DiffLine>, dir: string, name: string, add: number, del: number, why: string, };

export type FileSummary = { count: number, token?: string, criterion?: number, edited?: boolean, dir: string, name: string, add: number, del: number, why: string, };

export type FileVersion = "before" | "after";

export type GrantMode = "read" | "each" | "auto";

export type HomeArgs = { modelChoice?: ModelChoice, who?: ExecutorId, mode?: GrantMode, project?: string, text?: string, };

export type KnowledgeArgs = { project: string, };

export type KnowledgeChange = { "op": "correct", id: string, text: string, } | { "op": "pin", id: string, pinned: boolean, } | { "op": "local", id: string, } | { "op": "confirm", id: string, } | { "op": "delete", id: string, } | { "op": "acceptProposal", id: string, text: string | null, } | { "op": "ignoreProposal", id: string, } | { "op": "reviewPack", id: string, version: number, step: PackStep, } | { "op": "rejectPack", id: string, version: number, reason: string, } | { "op": "disablePack", id: string, version: number, };

export type LogLine = { at: string, text: string, bad?: boolean, };

export type McpEntry = { name: string, hints: Array<string>, effect: string | null, seconds: number, };

export type McpService = { id: string, name: string, location: string, tools: Array<McpTool>, };

export type McpState = "pending" | "approved" | "unsupported" | "blocked" | "removed";

export type McpTool = { name: string, description: string, claimed: string, registered?: string, readOnly?: boolean, };

export type MemoryData = { project: string, projects: Array<string>, records: Array<MemoryRecord>, drafts: Array<MemoryDraft>, };

export type MemoryDraft = { id: string, text: string, why: string, };

export type MemoryHistoryItem = { mark: MemoryMark, text: string, when: string, };

export type MemoryMark = "you" | "ok" | "now" | "write";

export type MemoryOperation = { "op": "project", project: string, } | { "op": "edit", project: string, id: string, text: string, } | { "op": "remember", project: string, id: string, text: string, asSuggested?: boolean, } | { "op": "pin", project: string, id: string, pinned: boolean, } | { "op": "delete", project: string, id: string, confirmed: DeletionConfirmation, } | { "op": "dismiss", project: string, id?: string, };

export type MemoryProposal = { id: string, summary: string, text: string, evidence: Array<string>, sessions?: Array<string>, editable: boolean, };

export type MemoryRecord = { id: string, topic: string, text: string, source: string, pinned: boolean, history: Array<MemoryHistoryItem>, except: string, cues: Array<string>, verify: string, external: boolean, x: number, y: number, depth: number, label?: string, };

export type ModelChoice = { model: string, effort: string, };

export type ModelDetails = { defaultEffort: string, name: string, context: string, tools: boolean, images: boolean, efforts: Array<string>, destination: string, results: string | null, };

export type ModelProfile = { name: string, service: string, address: string, context: number, tools: string, images: string, edits: string, reasoning: string, results: Array<ModelResult>, advice: string, accuracy: number, speed: number, tested: string, };

export type ModelResult = { name: string, failure?: string, };

export type MonitorEvent = { time: string, mark: EventMark, text: string, };

export type MonitorRoute = "/monitor/compare" | `/session/${string}`;

export type MonitorTask = {
/**
 * Longest recorded run, excluding nested tool and model timings.
 */
longestRunMs?: string, project?: string, when?: string, readers?: Array<ReaderSummary>, caption?: string, canInterrupt?: boolean, verdict?: CheckOutcome, id: string, name: string, who: string, route: MonitorRoute, status: Status, doing: string, used: string, total: number, points: Array<TrailPoint>, };

export type NativeConnections = { project: string, revision: string, providers: Array<ProviderStatus>, profiles: Array<ModelDetails>, };

export type NativeProvider = "openai" | "deepseek";

export type NativeReview = { project: string, host: string, provider: NativeProvider, op: ConnectionOperation, };

export type NativeTrial = { host: string | null, seconds: number, turns: number, tokens: number, maxMicros: number, };

export type Overview = { recorded?: RecordedTotals, ticks: Array<TimelineTick>, tasks: Array<MonitorTask>, running: number, waiting: number, doneToday: number, blockedToday: number, events: Array<MonitorEvent>, tokens: Array<TokenShare>, };

export type Pack = { id: string, name: string, version: number, description: string, when: string, limits: string, sources: Array<string>, used: number, overhead: number, trials: Array<[string, boolean, boolean]>, enabled: boolean, };

export type PackBehavior = "verified" | "failed" | "insufficient";

export type PackComparison = { observed: number, planned: number, baseline: number, candidate: number, behavior: PackBehavior, };

export type PackProgress = { triggered: number, required: number, };

export type PackStep = "trial" | "activate";

export type Page<T> = { rows: Array<T>, offset: number, total: number, };

export type PageArgs = { id: string, offset: number, limit: number, };

export type PanelTab = "diff" | "term" | "check" | "plan" | "preview" | "log";

export type Policy = "local" | "listed" | "any";

export type PreferenceKey = "showHints" | "keepDrafts" | "checkTests" | "checkFormatting" | "reviewMemory" | "evaluatePacks" | "notifyApproval" | "notifyCompletion" | "notifyUpdates";

export type Preferences = { showHints: boolean, keepDrafts: boolean, checkTests: boolean, checkFormatting: boolean, reviewMemory: boolean, evaluatePacks: boolean, notifyApproval: boolean, notifyCompletion: boolean, notifyUpdates: boolean, };

export type Preflight = { filesOnly?: boolean, executors?: Array<ExecutorChoice>, revision?: string, model?: string, effort?: string, profiles?: Array<ModelDetails>, sample: string, criteria: Array<PreflightCriterion>, carried: Array<CarriedItem>, };

export type PreflightCriterion = { choice?: string, name: string, from: string, how: string, mark: PreflightMark, };

export type PreflightMark = "you" | "mem" | "folder";

export type PreviewElement = { revision: string, tag: string, text: string, };

export type ProgressLine = { "action": "read", "value": number } | { "action": "search", "value": number } | { "action": "edit", "value": number } | { "action": "command", "value": number } | { "action": "tool", "value": number } | { "action": "running", "value": number } | { "action": "completed", "value": number } | { "action": "failed", "value": number } | { "action": "cancelled", "value": number } | { "action": "hook" } | { "action": "hookAllowed" } | { "action": "hookWarning" } | { "action": "hookCheck" } | { "action": "hookBlocked" } | { "action": "hookIgnored" } | { "action": "pack" } | { "action": "usage", "value": string } | { "action": "limited" } | { "action": "checkPassed" } | { "action": "checkFailed" } | { "action": "checkUnknown" };

export type Project = { id?: string, available?: boolean, name: string, sessions: Array<SessionSummary>, };

export type ProjectAccess = { revision: string, policy: Policy, openai: boolean, deepseek: boolean, search: boolean, fetch: boolean, domains: Array<string>, skills: Array<ProjectSkill>, directoryBytes: number, connections: Array<Traffic>, logAvailable: boolean, };

export type ProjectKnowledge = { revision: string, memories: Array<ProjectMemory>, proposals: Array<MemoryProposal>, packs: Array<ProjectPack>, learning: boolean, };

export type ProjectMemory = { id: string, topic: string, scope: string, text: string, cues: Array<string>, status: string, pinned: boolean, local: boolean, rank: number | null, source: string, details: string, evidence: Array<string>, sessions?: Array<string>, };

export type ProjectPack = { comparison?: PackComparison, trial?: PackProgress, id: string, title: string, version: number, stage: string, selected: boolean, proven: boolean, skill: string, policy: string, checks: string, origin: string, evaluation: string, review: PackStep | null, rejectable: boolean, };

export type ProjectService = { name: string, command: string, requested: Array<string>, selected: Array<string>, status: McpState, granted: boolean, discovered: boolean, tools: Array<McpEntry>, };

export type ProjectSetting = { "op": "recall", enabled: boolean, } | { "op": "learning", enabled: boolean, } | { "op": "folders", paths: Array<string>, } | { "op": "importKey", };

export type ProjectSettings = { revision: string, checks: Array<string>, instructions: boolean, folders: Array<string>, foldersNeedReview: boolean, recall: boolean, learning: boolean | null, allowImport: boolean, };

export type ProjectSkill = { name: string, purpose: string, origin: SkillOrigin, path: string, bytes: number | null, usage: Usage, };

export type Proof = { state: ProofState, title: string, text: string, };

export type ProofState = "ok" | "bad" | "ask" | "now";

export type ProviderStatus = { provider: NativeProvider, host: string, defaultModel: string, granted: boolean, hasKey: boolean, importedAt: string | null, configured: boolean, next: ConnectionOperation | null, operations: Array<ConnectionOperation>, reason: string | null, };

export type PublicationDetails = { applied: Array<string>, pending: Array<string>, conflicts: Array<string>, revised: boolean, };

export type QuoteIcon = "file";

export type ReaderState = "running" | "completed" | "failed" | "cancelled" | "interrupted" | "stale" | "unconfirmed";

export type ReaderSummary = { state: ReaderState, requests: number, input: string, output: string, usdMicros: string, };

export type Receipt = { output: string, finished: string, durationMs: string, truncated: boolean, };

export type RecordedTotals = { unavailable: number, completed: number, failed: number, };

export type Recovery = { title: string, note: string, steps: Array<RecoveryStep>, files: Array<FileDiff>, footnote: string, };

export type RecoveryOption = { title: string, note: string, action: string, result: string, next?: string, };

export type RecoveryState = "ok" | "again" | "ask";

export type RecoveryStep = { state: RecoveryState, verb: string, what: string, result: string, };

export type Refusal = { code: string, details: { [key in string]: string }, };

export type RepositoryService = { name: string, source: string, command: string, requested: Array<string>, granted: Array<string>, state: RepositoryState, };

export type RepositoryState = "pending" | "running" | "disabled";

export type RunControl = { "phase": "running", token: string, } | { "phase": "requested" } | { "phase": "paused", token: string, };

export type ScopeIcon = "folder" | "globe" | "lock";

export type SecurityMark = "shield";

export type Selection = { revision: string, omit: Array<string>, };

export type Sequence = number;

export type Session = { files: Array<FileDiff>, output: Array<string>, log: Array<LogLine>, filesOnly?: boolean, previewProject?: string, canTakeOver?: boolean, problem?: SessionProblem, id: string, project: string, name: string, note?: string, who: ExecutorId, modelChoice?: ModelChoice, mode: GrantMode, checks: SessionChecks, usage: string, running: boolean, items: Array<SessionItem>, hint: string, queued?: string, queueToken?: string, queueCount?: number, checkpoint?: number, canControl?: boolean, canInterrupt?: boolean, runControl?: RunControl, planning?: boolean, canProceed?: boolean, plan?: Array<string>, verdict?: CheckOutcome, publication?: PublicationDetails, tabs: Array<PanelTab>, panelOpen: boolean, diffNote?: string, preview?: SessionPreview, commands: Array<CommandRun>, criteria: Array<Criterion>, carried: Array<CarriedItem>, scope: Array<SessionScope>, };

export type SessionArgs = { id: string, };

export type SessionChecks = { passed: number, running: number, total: number, };

export type SessionEvent = { "kind": "changed", seq: Sequence, id: string, };

export type SessionItem = { "kind": "progress", seq: Sequence, step: ProgressLine, } | { "kind": "user", text: string, quote?: SessionQuote, } | { "kind": "text", text: string, } | { "kind": "by", who: string, } | { "kind": "earlier", text: string, } | { "kind": "step", icon: StepIcon, text: string, add?: number, del?: number, tail?: string, detail?: Array<string>, open?: string, } | { "kind": "memory", text: string, used: string, skipped: string, } | { "kind": "approval", request: ApprovalRequest, } | { "kind": "question", request: string, digest: string, question: string, options: Array<string>, } | { "kind": "broken", run: BrokenRun, } | { "kind": "recovery", recovery: Recovery, };

export type SessionPreview = { title: string, columns: Array<string>, rows: Array<Array<string>>, action: string, };

export type SessionProblem = { code: string, choices: Array<TaskRemedy>, remaining?: WorkerBalance, };

export type SessionQuote = { icon: QuoteIcon, label: string, };

export type SessionScope = { icon: ScopeIcon, text: string, };

export type SessionSummary = { revision?: string, id: string, name: string, status: Status, when?: string, route?: SummaryRoute, };

export type SessionView = { files: Array<FileSummary>, filesOnly?: boolean, previewProject?: string, canTakeOver?: boolean, problem?: SessionProblem, id: string, project: string, name: string, note?: string, who: ExecutorId, modelChoice?: ModelChoice, mode: GrantMode, checks: SessionChecks, usage: string, running: boolean, items: Array<SessionItem>, hint: string, queued?: string, queueToken?: string, queueCount?: number, checkpoint?: number, canControl?: boolean, canInterrupt?: boolean, runControl?: RunControl, planning?: boolean, canProceed?: boolean, plan?: Array<string>, verdict?: CheckOutcome, publication?: PublicationDetails, tabs: Array<PanelTab>, panelOpen: boolean, diffNote?: string, preview?: SessionPreview, commands: Array<CommandRun>, criteria: Array<Criterion>, carried: Array<CarriedItem>, scope: Array<SessionScope>, };

export type SettingsData = { project: string, version: string, models: Array<ModelProfile>, current: string, preferences: Preferences, };

export type SettingsOperation = { "op": "preference", key: PreferenceKey, value: boolean, } | { "op": "select", model: string, } | { "op": "retest", model: string, } | { "op": "address", model: string, address: string, };

export type SetupData = { readOnly: boolean, model: string, server: string, project: string, path: string, learning?: boolean, };

export type SetupOperation = { op: SetupStep, scene?: string, };

export type SetupStep = "readonly" | "start" | "model" | "project" | "learn" | "skip";

export type SharedPreferences = { revision: string, values: UserPreferences, };

export type Skill = { name: string, origin: SkillOrigin, tokens: number, purpose: string, instructions: string, path: string, added: string, last: string, usage: Usage, script?: string, wants?: string, };

export type SkillOrigin = "builtin" | "user" | "project";

export type Snapshot<T> = { seq: Sequence, data: T, };

export type StartupMode = "initial" | "readOnly" | "fileReview" | "local";

export type Status = "idle" | "now" | "ask" | "bad" | "term" | "done";

export type StepIcon = "eye" | "edit" | "ok" | "bad" | "now";

export type SummaryRoute = "/monitor/compare";

export type TaskRemedy = "retry" | "continue" | "restart" | "discard";

export type TimelineTick = { label: string, x: number, };

export type TokenShare = { who: string, share?: number, text: string, };

export type ToolChange = { "op": "registerLocal", name: string, command: string, args: Array<string>, env: Array<string>, } | { "op": "registerRemote", name: string, url: string, } | { "op": "reviewServer", name: string, env: Array<string>, } | { "op": "discover", name: string, } | { "op": "rule", name: string, tool: string, effect: string, seconds: number, } | { "op": "revoke", name: string, } | { "op": "trial", who: ExecutorId, };

export type ToolsData = { executors: Array<Executor>, services: Array<McpService>, repository?: RepositoryService, availableService?: McpService, availableExecutor?: Executor, };

export type ToolsOperation = { "op": "approve", command: string, granted: Array<string>, } | { "op": "disable" } | { "op": "review" } | { "op": "addService" } | { "op": "addExecutor" } | { "op": "trial", name: string, } | { "op": "upgrade", name: string, };

export type Traffic = { kind: string, domain: string, outcome: string, count: number, };

export type TrailKind = "you" | "mem" | "write" | "ok" | "bad" | "now" | "ask" | "idle";

export type TrailPoint = { time: string,
/**
 * Position on the shared timeline from 0 to 50.
 */
x: number, passed: number, kind: TrailKind, title: string, };

export type TrayTask = { id: string, project: string, name: string, comparison: boolean, status: Status, };

export type TurnReview = { project: string, model: string, plan: boolean, };

export type UpdateStep = "enable" | "disable" | "check" | "install";

export type UpdateView = { configured: boolean, authorized: boolean, enabled: boolean, current: string, available: string | null, failed: boolean, };

export type Usage = "auto" | "manual" | "off";

export type UserData = { directory: string, bytes: string | null, available: boolean, importedAt: string | null, profiles: Array<ModelDetails>, };

export type UserPreferences = { startup: StartupMode, updateProject: string | null, model: string, effort: string, maxMicros: number | null, executor: ExecutorId, mode: GrantMode, modifiedEnter: boolean, queue: boolean, closeToTray: boolean, notifyApproval: boolean, notifyCompletion: boolean, notifyFailure: boolean, theme: string, size: number, reduceMotion: boolean, };

export type VerificationDetails = { baseline: string, snapshot: string, inputsSha256: string, original?: CheckOutcome, candidate: CheckOutcome, changed: Array<string>, added: Array<string>, helpers: Array<string>, review: Array<string>, omitted: number, };

export type Views = { settings: [null, SettingsData], preferences: [null, SharedPreferences], tray: [null, Array<TrayTask>], previewPick: [KnowledgeArgs, PreviewElement | null], userData: [null, UserData], projectSettings: [KnowledgeArgs, ProjectSettings], nativeConnections: [KnowledgeArgs, NativeConnections], setup: [null, SetupData], updates: [KnowledgeArgs, UpdateView], errors: [null, ErrorData], packs: [null, Array<Pack>], memory: [null, MemoryData], knowledge: [KnowledgeArgs, ProjectKnowledge], knowledgeReview: [KnowledgeArgs, ApprovalRequest | null], equipment: [KnowledgeArgs, Equipment], tools: [null, ToolsData], projectAccess: [KnowledgeArgs, ProjectAccess], access: [null, AccessData], overview: [null, Overview], delivery: [null, Delivery], evidence: [SessionArgs, DeliveryEvidence], compare: [null, Comparison], comparison: [ComparisonArgs, ComparisonView], composer: [ComposerArgs, ComposerInfo], home: [HomeArgs, Preflight], projects: [null, Array<Project>], session: [SessionArgs, SessionView], diff: [DiffArgs, Page<DiffLine>], output: [PageArgs, Page<string>], log: [PageArgs, Page<LogLine>], };

export type WorkerBalance = { seconds: number, turns: number, tokens: number, };
