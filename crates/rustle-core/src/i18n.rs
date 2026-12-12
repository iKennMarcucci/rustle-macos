#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    En,
    Es,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::En, Language::Es];

    /// Picks the first supported language from the system's ordered preferences.
    ///
    /// # Arguments
    /// * `preferred` - BCP 47 tags such as `es-CO` or `en-US`, most preferred first.
    ///
    /// # Returns
    /// The first supported language, or English.
    pub fn from_preferred(preferred: &[String]) -> Self {
        preferred
            .iter()
            .find_map(|tag| Self::from_tag(tag))
            .unwrap_or(Language::En)
    }

    /// Maps a BCP 47 tag to a supported language by its primary subtag.
    ///
    /// # Arguments
    /// * `tag` - A language tag such as `es-419`.
    ///
    /// # Returns
    /// The language, or `None` when unsupported.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.split(['-', '_']).next()?.to_ascii_lowercase();
        match primary.as_str() {
            "en" => Some(Language::En),
            "es" => Some(Language::Es),
            _ => None,
        }
    }

    /// Returns the language name written in that language.
    ///
    /// # Returns
    /// "English" or "Español".
    pub fn native_name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Es => "Español",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LanguagePreference {
    #[default]
    System,
    Fixed(Language),
}

impl LanguagePreference {
    /// Resolves the preference against the system language list.
    ///
    /// # Arguments
    /// * `preferred` - The system's ordered language tags.
    ///
    /// # Returns
    /// The language to display.
    pub fn resolve(self, preferred: &[String]) -> Language {
        match self {
            LanguagePreference::System => Language::from_preferred(preferred),
            LanguagePreference::Fixed(language) => language,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Text {
    AppName,
    TabSessions,
    TabJobs,
    TabControl,
    TabAlias,
    SessionsEmptyTitle,
    SessionsEmptyBody,
    JobsEmptyTitle,
    JobsEmptyBody,
    ControlEmptyTitle,
    ControlEmptyBody,
    AliasEmptyTitle,
    AliasEmptyBody,
    NewSession,
    NewIncognitoSession,
    HistoryUnavailable,
    NewJob,
    NewHost,
    NewAlias,
    Search,
    PaneWelcomeTitle,
    PaneWelcomeBody,
    ToggleSidebar,
    MenuApp,
    MenuFile,
    MenuEdit,
    MenuView,
    MenuWindow,
    About,
    Quit,
    CloseWindow,
    Minimize,
    Appearance,
    AppearanceSystem,
    AppearanceDark,
    AppearanceLight,
    LanguageMenu,
    LanguageSystem,
    ClickSound,
    ComponentGallery,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Undo,
    Redo,
    Buttons,
    Inputs,
    Lists,
    Overlays,
    Feedback,
    Typography,
    Colors,
    Primary,
    Secondary,
    Ghost,
    Danger,
    Disabled,
    Small,
    Cancel,
    Confirm,
    Delete,
    Rename,
    Duplicate,
    Name,
    NamePlaceholder,
    Command,
    CommandPlaceholder,
    EnableFeature,
    ShowMenu,
    ShowModal,
    ShowToast,
    ModalTitle,
    ModalBody,
    ToastSaved,
    ToastFailed,
    TooltipHint,
    ScrollHint,
    Running,
    Stopped,
    Failed,
    Connected,
    Close,
    ComingSoon,
    Layout,
    ShowSidebar,
    HideSidebar,
    CloseSession,
    ClearBuffer,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FrameStats,
    SessionEnded,
    ExitCode,
    Restart,
    SpawnFailed,
    OpenLink,
    CopyLink,
    CopyCommand,
    CopyOutput,
    MenuTerminal,
    SearchHistory,
    NoMatches,
    SuggestionsOn,
    SuggestionsOff,
    SplitRight,
    SplitDown,
    ClosePane,
    SelectPaneLeft,
    SelectPaneRight,
    SelectPaneAbove,
    SelectPaneBelow,
    OpenSessions,
    SessionHistory,
    Pin,
    Unpin,
    Pinned,
    Incognito,
    IncognitoOn,
    IncognitoOff,
    IncognitoTitle,
    IncognitoBody,
    TurnOn,
    SessionOptions,
    DeleteAll,
    DeleteSessionTitle,
    DeleteSessionBody,
    DeleteAllTitle,
    DeleteFailed,
    StorageUsed,
    NewSessionOptions,
    OpenSession,
    OpenFailed,
    ResetAllData,
    ResetTitle,
    ResetBody,
    ResetConfirm,
    NothingToRemove,
    RustleAliases,
    ShellAliases,
    EditAlias,
    Description,
    AliasNamePlaceholder,
    AliasCommandPlaceholder,
    DescriptionPlaceholder,
    Save,
    Back,
    Edit,
    TypeInTerminal,
    AliasOptions,
    DeleteAliasTitle,
    DeleteAliasBody,
    DiscardTitle,
    DiscardBody,
    Discard,
    Copied,
    AliasSaveFailed,
    AliasReadFailed,
    Retry,
    AliasEmptyName,
    AliasNameTooLong,
    AliasReservedWord,
    AliasDuplicate,
    AliasEmptyCommand,
    AliasCommandTooLong,
    AliasOneLine,
    AliasDescriptionTooLong,
    OtherTerminals,
    SetUp,
    RcTitle,
    RcBody,
    Apply,
    NotNow,
    RcAddedByYou,
    RcCreatesFile,
    CopyLine,
    RcEditFailed,
    RcUpdated,
    JobOptions,
    RunJob,
    EditJob,
    DeleteJobTitle,
    DeleteJobBody,
    NeverRun,
    JobSteps,
    AddStep,
    IfItFails,
    PolicyStop,
    PolicyContinue,
    PolicyRetry,
    RetryTimes,
    MoveUp,
    MoveDown,
    RemoveStep,
    JobVariables,
    JobVariablesHint,
    DefaultValue,
    SecretVariable,
    SecretHint,
    JobFolder,
    JobFolderPlaceholder,
    JobEnvironment,
    AddEnvVar,
    RemoveEnvVar,
    EnvNamePlaceholder,
    EnvValuePlaceholder,
    JobRunIn,
    ModeVisible,
    ModeBackground,
    SummaryVisible,
    SummaryBackground,
    JobNamePlaceholder,
    StepPlaceholder,
    JobSaveFailed,
    JobDeleteFailed,
    JobsReadFailed,
    JobRuns,
    NoRunsYet,
    JobSchedule,
    WithFailures,
    Paused,
    RunAgain,
    PauseRun,
    ResumeRun,
    StopRun,
    OpenRun,
    RunStarting,
    RunStopping,
    Succeeded,
    RunStopped,
    CouldNotStart,
    Interrupted,
    Skipped,
    LastRun,
    PlayBody,
    SecretNotSaved,
    ShortSecret,
    StopJobTitle,
    StopAndClose,
    KeepRunning,
    QuitRunningTitle,
    StopAndQuit,
    DeleteRunningJobBody,
    EnvNotCaptured,
    RunStartFailed,
    RunHistory,
    ClearRuns,
    ClearRunsTitle,
    DeleteRunTitle,
    DeleteRunBody,
    RunDeleteFailed,
    RunLogFailed,
    RunOptions,
    TriggerManual,
    TriggerScheduled,
    SkipClosed,
    SkipAsleep,
    SkipBusy,
    OutputNotKept,
    OutputMissing,
    StepNotRun,
    ScheduleOff,
    ScheduleEvery,
    ScheduleCron,
    UnitMinutes,
    UnitHours,
    UnitDays,
    CronHint,
    NextRun,
    CronPlaceholder,
}

/// Returns the user-facing string for a key in a language.
///
/// # Arguments
/// * `language` - The display language.
/// * `key` - The text key.
///
/// # Returns
/// The translated string.
pub fn text(language: Language, key: Text) -> &'static str {
    match language {
        Language::En => english(key),
        Language::Es => spanish(key),
    }
}

/// Returns the English catalog entry for a key.
///
/// # Arguments
/// * `key` - The text key.
///
/// # Returns
/// The English string.
fn english(key: Text) -> &'static str {
    match key {
        Text::AppName => "Rustle",
        Text::TabSessions => "Sessions",
        Text::TabJobs => "Jobs",
        Text::TabControl => "Control",
        Text::TabAlias => "Alias",
        Text::SessionsEmptyTitle => "No sessions yet",
        Text::SessionsEmptyBody => "Open a terminal session to start working.",
        Text::JobsEmptyTitle => "No jobs yet",
        Text::JobsEmptyBody => "Save commands you run often and launch them with one click.",
        Text::ControlEmptyTitle => "No hosts yet",
        Text::ControlEmptyBody => "Add an SSH host to connect to it from here.",
        Text::AliasEmptyTitle => "No aliases yet",
        Text::AliasEmptyBody => "Create shortcuts for long commands.",
        Text::NewSession => "New session",
        Text::NewIncognitoSession => "New Incognito Session",
        Text::HistoryUnavailable => "Session history is unavailable, so sessions won't be saved",
        Text::NewJob => "New job",
        Text::NewHost => "New host",
        Text::NewAlias => "New alias",
        Text::Search => "Search",
        Text::PaneWelcomeTitle => "Welcome to Rustle",
        Text::PaneWelcomeBody => "Open a session to start working.",
        Text::ToggleSidebar => "Toggle Sidebar",
        Text::MenuApp => "Rustle",
        Text::MenuFile => "File",
        Text::MenuEdit => "Edit",
        Text::MenuView => "View",
        Text::MenuWindow => "Window",
        Text::About => "About Rustle",
        Text::Quit => "Quit Rustle",
        Text::CloseWindow => "Close Window",
        Text::Minimize => "Minimize",
        Text::Appearance => "Appearance",
        Text::AppearanceSystem => "Use System Setting",
        Text::AppearanceDark => "Dark",
        Text::AppearanceLight => "Light",
        Text::LanguageMenu => "Language",
        Text::LanguageSystem => "Use System Language",
        Text::ClickSound => "Click Sound",
        Text::ComponentGallery => "Component Gallery",
        Text::Cut => "Cut",
        Text::Copy => "Copy",
        Text::Paste => "Paste",
        Text::SelectAll => "Select All",
        Text::Undo => "Undo",
        Text::Redo => "Redo",
        Text::Buttons => "Buttons",
        Text::Inputs => "Inputs",
        Text::Lists => "Lists",
        Text::Overlays => "Overlays",
        Text::Feedback => "Feedback",
        Text::Typography => "Typography",
        Text::Colors => "Colors",
        Text::Primary => "Primary",
        Text::Secondary => "Secondary",
        Text::Ghost => "Ghost",
        Text::Danger => "Danger",
        Text::Disabled => "Disabled",
        Text::Small => "Small",
        Text::Cancel => "Cancel",
        Text::Confirm => "Confirm",
        Text::Delete => "Delete",
        Text::Rename => "Rename",
        Text::Duplicate => "Duplicate",
        Text::Name => "Name",
        Text::NamePlaceholder => "e.g. Production API",
        Text::Command => "Command",
        Text::CommandPlaceholder => "e.g. npm run dev",
        Text::EnableFeature => "Enable notifications",
        Text::ShowMenu => "Show menu",
        Text::ShowModal => "Show dialog",
        Text::ShowToast => "Show toast",
        Text::ModalTitle => "Delete this job?",
        Text::ModalBody => "The job and its history will be removed. This cannot be undone.",
        Text::ToastSaved => "Changes saved",
        Text::ToastFailed => "Could not connect to the host",
        Text::TooltipHint => "Hover to see a tooltip",
        Text::ScrollHint => "Scroll to see the scrollbar",
        Text::Running => "Running",
        Text::Stopped => "Stopped",
        Text::Failed => "Failed",
        Text::Connected => "Connected",
        Text::Close => "Close",
        Text::ComingSoon => "Coming in a later version",
        Text::Layout => "Layout",
        Text::ShowSidebar => "Show sidebar",
        Text::HideSidebar => "Hide sidebar",
        Text::CloseSession => "Close Session",
        Text::ClearBuffer => "Clear Buffer",
        Text::ZoomIn => "Bigger",
        Text::ZoomOut => "Smaller",
        Text::ActualSize => "Default Size",
        Text::FrameStats => "Frame Stats",
        Text::SessionEnded => "Session ended",
        Text::ExitCode => "exit code",
        Text::Restart => "Restart",
        Text::SpawnFailed => "Couldn't start the shell",
        Text::OpenLink => "Open Link",
        Text::CopyLink => "Copy Link",
        Text::CopyCommand => "Copy Command",
        Text::CopyOutput => "Copy Output",
        Text::MenuTerminal => "Terminal",
        Text::SearchHistory => "Search history",
        Text::NoMatches => "No matches",
        Text::SuggestionsOn => "Suggestions on (click to turn off)",
        Text::SuggestionsOff => "Suggestions off (click to turn on)",
        Text::SplitRight => "Split Right",
        Text::SplitDown => "Split Down",
        Text::ClosePane => "Close Pane",
        Text::SelectPaneLeft => "Select Pane on the Left",
        Text::SelectPaneRight => "Select Pane on the Right",
        Text::SelectPaneAbove => "Select Pane Above",
        Text::SelectPaneBelow => "Select Pane Below",
        Text::OpenSessions => "Open",
        Text::SessionHistory => "History",
        Text::Pin => "Pin",
        Text::Unpin => "Unpin",
        Text::Pinned => "Pinned",
        Text::Incognito => "Incognito",
        Text::IncognitoOn => "Turn On Incognito",
        Text::IncognitoOff => "Turn Off Incognito",
        Text::IncognitoTitle => "Turn on incognito?",
        Text::IncognitoBody => {
            "Rustle deletes what it saved for this session and stops saving it. macOS may keep local Time Machine snapshots for up to about 24 hours."
        }
        Text::TurnOn => "Turn On",
        Text::SessionOptions => "Session Options",
        Text::DeleteAll => "Delete All…",
        Text::DeleteSessionTitle => "Delete this session?",
        Text::DeleteSessionBody => {
            "Rustle removes its commands and output from this Mac. macOS may keep local Time Machine snapshots for up to about 24 hours."
        }
        Text::DeleteAllTitle => "Delete all history?",
        Text::DeleteFailed => "Rustle could not delete everything; try again",
        Text::StorageUsed => "Storage",
        Text::NewSessionOptions => "New Session Options",
        Text::OpenSession => "Open",
        Text::OpenFailed => "Rustle could not open this session",
        Text::ResetAllData => "Reset and Remove All Data…",
        Text::ResetTitle => "Remove all of Rustle's data?",
        Text::ResetBody => {
            "Rustle closes every session, removes its session history, settings, aliases and logs from this Mac, takes its line out of your shell's startup files, and quits. macOS may keep local Time Machine snapshots for up to about 24 hours."
        }
        Text::ResetConfirm => "Remove and Quit",
        Text::NothingToRemove => "Nothing to remove",
        Text::RustleAliases => "Rustle aliases",
        Text::ShellAliases => "From your shell",
        Text::EditAlias => "Edit alias",
        Text::Description => "Description (optional)",
        Text::AliasNamePlaceholder => "e.g. gs",
        Text::AliasCommandPlaceholder => "e.g. git status",
        Text::DescriptionPlaceholder => "What it does",
        Text::Save => "Save",
        Text::Back => "Back",
        Text::Edit => "Edit",
        Text::TypeInTerminal => "Type in terminal",
        Text::AliasOptions => "Alias options",
        Text::DeleteAliasTitle => "Delete this alias?",
        Text::DeleteAliasBody => {
            "Rustle removes it from aliases.sh. Shells that are already open stop using it at their next command."
        }
        Text::DiscardTitle => "Discard changes?",
        Text::DiscardBody => "What you changed in this form is lost.",
        Text::Discard => "Discard",
        Text::Copied => "Copied",
        Text::AliasSaveFailed => "Rustle couldn't save aliases.sh",
        Text::AliasReadFailed => "Rustle couldn't read aliases.sh",
        Text::Retry => "Retry",
        Text::AliasEmptyName => "Give it a name",
        Text::AliasNameTooLong => "Use at most 64 characters",
        Text::AliasReservedWord => "This is a shell keyword",
        Text::AliasDuplicate => "Another Rustle alias has this name",
        Text::AliasEmptyCommand => "Write the command it runs",
        Text::AliasCommandTooLong => "Use at most 4096 characters",
        Text::AliasOneLine => "Use a single line",
        Text::AliasDescriptionTooLong => "Use at most 200 characters",
        Text::OtherTerminals => "Other terminals",
        Text::SetUp => "Set up…",
        Text::RcTitle => "Use your aliases in other terminals",
        Text::RcBody => {
            "Rustle adds this line at the end of your shell's startup file, so Terminal, iTerm and other apps load aliases.sh too. Turn a file off to take the line out."
        }
        Text::Apply => "Apply",
        Text::NotNow => "Not now",
        Text::RcAddedByYou => "Added by you; Rustle leaves it alone",
        Text::RcCreatesFile => "The file will be created",
        Text::CopyLine => "Copy line",
        Text::RcEditFailed => {
            "Rustle couldn't change this file. Copy the line and paste it at the end yourself."
        }
        Text::RcUpdated => "Startup files updated",
        Text::JobOptions => "Job options",
        Text::RunJob => "Run",
        Text::EditJob => "Edit job",
        Text::DeleteJobTitle => "Delete this job?",
        Text::DeleteJobBody => "The job and its run history are removed.",
        Text::NeverRun => "Never run",
        Text::JobSteps => "Steps",
        Text::AddStep => "Add step",
        Text::IfItFails => "If it fails",
        Text::PolicyStop => "Stop",
        Text::PolicyContinue => "Continue",
        Text::PolicyRetry => "Retry",
        Text::RetryTimes => "times",
        Text::MoveUp => "Move up",
        Text::MoveDown => "Move down",
        Text::RemoveStep => "Remove step",
        Text::JobVariables => "Variables",
        Text::JobVariablesHint => "Asked for each time the job runs.",
        Text::DefaultValue => "Default",
        Text::SecretVariable => "Secret",
        Text::SecretHint => "Asked every time and never saved.",
        Text::JobFolder => "Folder",
        Text::JobFolderPlaceholder => "Home folder",
        Text::JobEnvironment => "Environment",
        Text::AddEnvVar => "Add variable",
        Text::RemoveEnvVar => "Remove variable",
        Text::EnvNamePlaceholder => "NAME",
        Text::EnvValuePlaceholder => "value",
        Text::JobRunIn => "Run in",
        Text::ModeVisible => "A session",
        Text::ModeBackground => "Background",
        Text::SummaryVisible => "Opens a session",
        Text::SummaryBackground => "Runs in the background",
        Text::JobNamePlaceholder => "Deploy staging",
        Text::StepPlaceholder => "npm run build",
        Text::JobSaveFailed => "Could not save the job",
        Text::JobDeleteFailed => "Could not delete the job",
        Text::JobsReadFailed => "Could not read the jobs",
        Text::JobRuns => "Runs",
        Text::NoRunsYet => "No runs yet",
        Text::JobSchedule => "Schedule",
        Text::WithFailures => "Finished with failures",
        Text::Paused => "Paused",
        Text::RunAgain => "Run again",
        Text::PauseRun => "Pause",
        Text::ResumeRun => "Resume",
        Text::StopRun => "Stop",
        Text::OpenRun => "Open",
        Text::RunStarting => "Starting…",
        Text::RunStopping => "Stopping…",
        Text::Succeeded => "Succeeded",
        Text::RunStopped => "Stopped",
        Text::CouldNotStart => "Couldn't start",
        Text::Interrupted => "Interrupted",
        Text::Skipped => "Skipped",
        Text::LastRun => "Last run",
        Text::PlayBody => "Fill in the values for this run.",
        Text::SecretNotSaved => "Secret · not saved",
        Text::ShortSecret => "Shorter than 4 characters, so the log won't hide it",
        Text::StopJobTitle => "Stop the job?",
        Text::StopAndClose => "Stop and close",
        Text::KeepRunning => "Keep running",
        Text::QuitRunningTitle => "Stop running jobs?",
        Text::StopAndQuit => "Stop and quit",
        Text::DeleteRunningJobBody => {
            "This job is running. Rustle stops it, then deletes the job and its run history."
        }
        Text::EnvNotCaptured => {
            "Rustle couldn't read your shell's environment, so this run uses Rustle's own."
        }
        Text::RunStartFailed => "Could not start the job",
        Text::RunHistory => "History",
        Text::ClearRuns => "Clear…",
        Text::ClearRunsTitle => "Clear this job's history?",
        Text::DeleteRunTitle => "Delete this run?",
        Text::DeleteRunBody => "Rustle removes this run and its output from this Mac.",
        Text::RunDeleteFailed => "Couldn't delete from the run history",
        Text::RunLogFailed => "Couldn't open this run's log",
        Text::RunOptions => "Run options",
        Text::TriggerManual => "Manual",
        Text::TriggerScheduled => "Scheduled",
        Text::SkipClosed => "Rustle was closed",
        Text::SkipAsleep => "The Mac was asleep",
        Text::SkipBusy => "The previous run was still going",
        Text::OutputNotKept => "Earlier output was not kept: this run reached its 10 MB limit",
        Text::OutputMissing => "No output was kept for this step",
        Text::StepNotRun => "This step did not run",
        Text::ScheduleOff => "Off",
        Text::ScheduleEvery => "Every",
        Text::ScheduleCron => "Cron",
        Text::UnitMinutes => "minutes",
        Text::UnitHours => "hours",
        Text::UnitDays => "days",
        Text::CronHint => {
            "minute · hour · day · month · weekday, e.g. 0 9 * * 1-5 runs weekdays at 09:00"
        }
        Text::NextRun => "Next run",
        Text::CronPlaceholder => "0 9 * * 1-5",
    }
}

/// Returns the Spanish catalog entry for a key.
///
/// # Arguments
/// * `key` - The text key.
///
/// # Returns
/// The Spanish string.
fn spanish(key: Text) -> &'static str {
    match key {
        Text::AppName => "Rustle",
        Text::TabSessions => "Sesiones",
        Text::TabJobs => "Tareas",
        Text::TabControl => "Control",
        Text::TabAlias => "Alias",
        Text::SessionsEmptyTitle => "Aún no hay sesiones",
        Text::SessionsEmptyBody => "Abre una sesión de terminal para empezar a trabajar.",
        Text::JobsEmptyTitle => "Aún no hay tareas",
        Text::JobsEmptyBody => "Guarda los comandos que usas a menudo y lánzalos con un clic.",
        Text::ControlEmptyTitle => "Aún no hay hosts",
        Text::ControlEmptyBody => "Agrega un host SSH para conectarte desde aquí.",
        Text::AliasEmptyTitle => "Aún no hay alias",
        Text::AliasEmptyBody => "Crea atajos para comandos largos.",
        Text::NewSession => "Nueva sesión",
        Text::NewIncognitoSession => "Nueva sesión incógnito",
        Text::HistoryUnavailable => {
            "El historial de sesiones no está disponible, así que las sesiones no se guardarán"
        }
        Text::NewJob => "Nueva tarea",
        Text::NewHost => "Nuevo host",
        Text::NewAlias => "Nuevo alias",
        Text::Search => "Buscar",
        Text::PaneWelcomeTitle => "Te damos la bienvenida a Rustle",
        Text::PaneWelcomeBody => "Abre una sesión para empezar a trabajar.",
        Text::ToggleSidebar => "Mostrar u ocultar barra lateral",
        Text::MenuApp => "Rustle",
        Text::MenuFile => "Archivo",
        Text::MenuEdit => "Edición",
        Text::MenuView => "Visualización",
        Text::MenuWindow => "Ventana",
        Text::About => "Acerca de Rustle",
        Text::Quit => "Salir de Rustle",
        Text::CloseWindow => "Cerrar ventana",
        Text::Minimize => "Minimizar",
        Text::Appearance => "Apariencia",
        Text::AppearanceSystem => "Usar ajuste del sistema",
        Text::AppearanceDark => "Oscura",
        Text::AppearanceLight => "Clara",
        Text::LanguageMenu => "Idioma",
        Text::LanguageSystem => "Usar idioma del sistema",
        Text::ClickSound => "Sonido de clic",
        Text::ComponentGallery => "Galería de componentes",
        Text::Cut => "Cortar",
        Text::Copy => "Copiar",
        Text::Paste => "Pegar",
        Text::SelectAll => "Seleccionar todo",
        Text::Undo => "Deshacer",
        Text::Redo => "Rehacer",
        Text::Buttons => "Botones",
        Text::Inputs => "Campos",
        Text::Lists => "Listas",
        Text::Overlays => "Superposiciones",
        Text::Feedback => "Avisos",
        Text::Typography => "Tipografía",
        Text::Colors => "Colores",
        Text::Primary => "Principal",
        Text::Secondary => "Secundario",
        Text::Ghost => "Fantasma",
        Text::Danger => "Peligro",
        Text::Disabled => "Desactivado",
        Text::Small => "Pequeño",
        Text::Cancel => "Cancelar",
        Text::Confirm => "Confirmar",
        Text::Delete => "Eliminar",
        Text::Rename => "Renombrar",
        Text::Duplicate => "Duplicar",
        Text::Name => "Nombre",
        Text::NamePlaceholder => "p. ej. API de producción",
        Text::Command => "Comando",
        Text::CommandPlaceholder => "p. ej. npm run dev",
        Text::EnableFeature => "Activar notificaciones",
        Text::ShowMenu => "Mostrar menú",
        Text::ShowModal => "Mostrar diálogo",
        Text::ShowToast => "Mostrar aviso",
        Text::ModalTitle => "¿Eliminar esta tarea?",
        Text::ModalBody => "Se eliminarán la tarea y su historial. No se puede deshacer.",
        Text::ToastSaved => "Cambios guardados",
        Text::ToastFailed => "No se pudo conectar con el host",
        Text::TooltipHint => "Pasa el cursor para ver un tooltip",
        Text::ScrollHint => "Desplázate para ver la barra de desplazamiento",
        Text::Running => "En ejecución",
        Text::Stopped => "Detenido",
        Text::Failed => "Falló",
        Text::Connected => "Conectado",
        Text::Close => "Cerrar",
        Text::ComingSoon => "Llegará en una próxima versión",
        Text::Layout => "Distribución",
        Text::ShowSidebar => "Mostrar barra lateral",
        Text::HideSidebar => "Ocultar barra lateral",
        Text::CloseSession => "Cerrar sesión",
        Text::ClearBuffer => "Limpiar búfer",
        Text::ZoomIn => "Aumentar",
        Text::ZoomOut => "Reducir",
        Text::ActualSize => "Tamaño predeterminado",
        Text::FrameStats => "Estadísticas de fotogramas",
        Text::SessionEnded => "Sesión terminada",
        Text::ExitCode => "código de salida",
        Text::Restart => "Reiniciar",
        Text::SpawnFailed => "No se pudo iniciar la shell",
        Text::OpenLink => "Abrir enlace",
        Text::CopyLink => "Copiar enlace",
        Text::CopyCommand => "Copiar comando",
        Text::CopyOutput => "Copiar salida",
        Text::MenuTerminal => "Terminal",
        Text::SearchHistory => "Buscar en el historial",
        Text::NoMatches => "Sin resultados",
        Text::SuggestionsOn => "Sugerencias activadas (clic para desactivar)",
        Text::SuggestionsOff => "Sugerencias desactivadas (clic para activar)",
        Text::SplitRight => "Dividir a la derecha",
        Text::SplitDown => "Dividir hacia abajo",
        Text::ClosePane => "Cerrar panel",
        Text::SelectPaneLeft => "Seleccionar panel de la izquierda",
        Text::SelectPaneRight => "Seleccionar panel de la derecha",
        Text::SelectPaneAbove => "Seleccionar panel de arriba",
        Text::SelectPaneBelow => "Seleccionar panel de abajo",
        Text::OpenSessions => "Abiertas",
        Text::SessionHistory => "Historial",
        Text::Pin => "Fijar",
        Text::Unpin => "Desfijar",
        Text::Pinned => "Fijada",
        Text::Incognito => "Incógnito",
        Text::IncognitoOn => "Activar incógnito",
        Text::IncognitoOff => "Desactivar incógnito",
        Text::IncognitoTitle => "¿Activar incógnito?",
        Text::IncognitoBody => {
            "Rustle borra lo que guardó de esta sesión y deja de guardarla. macOS puede conservar instantáneas locales de Time Machine hasta unas 24 horas."
        }
        Text::TurnOn => "Activar",
        Text::SessionOptions => "Opciones de la sesión",
        Text::DeleteAll => "Borrar todo…",
        Text::DeleteSessionTitle => "¿Borrar esta sesión?",
        Text::DeleteSessionBody => {
            "Rustle borra de este Mac sus comandos y su salida. macOS puede conservar instantáneas locales de Time Machine hasta unas 24 horas."
        }
        Text::DeleteAllTitle => "¿Borrar todo el historial?",
        Text::DeleteFailed => "Rustle no pudo borrarlo todo; inténtalo de nuevo",
        Text::StorageUsed => "Almacenamiento",
        Text::NewSessionOptions => "Opciones de nueva sesión",
        Text::OpenSession => "Abrir",
        Text::OpenFailed => "Rustle no pudo abrir esta sesión",
        Text::ResetAllData => "Restablecer y borrar todos los datos…",
        Text::ResetTitle => "¿Borrar todos los datos de Rustle?",
        Text::ResetBody => {
            "Rustle cierra todas las sesiones, borra de este Mac su historial de sesiones, sus ajustes, sus alias y sus registros, quita su línea de los archivos de inicio de tu shell y se cierra. macOS puede conservar instantáneas locales de Time Machine hasta unas 24 horas."
        }
        Text::ResetConfirm => "Borrar y salir",
        Text::NothingToRemove => "No hay nada que borrar",
        Text::RustleAliases => "Alias de Rustle",
        Text::ShellAliases => "De tu shell",
        Text::EditAlias => "Editar alias",
        Text::Description => "Descripción (opcional)",
        Text::AliasNamePlaceholder => "p. ej. gs",
        Text::AliasCommandPlaceholder => "p. ej. git status",
        Text::DescriptionPlaceholder => "Qué hace",
        Text::Save => "Guardar",
        Text::Back => "Volver",
        Text::Edit => "Editar",
        Text::TypeInTerminal => "Escribir en la terminal",
        Text::AliasOptions => "Opciones del alias",
        Text::DeleteAliasTitle => "¿Borrar este alias?",
        Text::DeleteAliasBody => {
            "Rustle lo quita de aliases.sh. Los shells que ya están abiertos dejan de usarlo en su siguiente comando."
        }
        Text::DiscardTitle => "¿Descartar los cambios?",
        Text::DiscardBody => "Se pierde lo que cambiaste en este formulario.",
        Text::Discard => "Descartar",
        Text::Copied => "Copiado",
        Text::AliasSaveFailed => "Rustle no pudo guardar aliases.sh",
        Text::AliasReadFailed => "Rustle no pudo leer aliases.sh",
        Text::Retry => "Reintentar",
        Text::AliasEmptyName => "Ponle un nombre",
        Text::AliasNameTooLong => "Usa como máximo 64 caracteres",
        Text::AliasReservedWord => "Es una palabra reservada del shell",
        Text::AliasDuplicate => "Ya hay un alias de Rustle con este nombre",
        Text::AliasEmptyCommand => "Escribe el comando que ejecuta",
        Text::AliasCommandTooLong => "Usa como máximo 4096 caracteres",
        Text::AliasOneLine => "Usa una sola línea",
        Text::AliasDescriptionTooLong => "Usa como máximo 200 caracteres",
        Text::OtherTerminals => "Otras terminales",
        Text::SetUp => "Configurar…",
        Text::RcTitle => "Usa tus alias en otras terminales",
        Text::RcBody => {
            "Rustle añade esta línea al final del archivo de inicio de tu shell, para que Terminal, iTerm y otras apps también carguen aliases.sh. Desactiva un archivo para quitar la línea."
        }
        Text::Apply => "Aplicar",
        Text::NotNow => "Ahora no",
        Text::RcAddedByYou => "Añadida por ti; Rustle no la toca",
        Text::RcCreatesFile => "Se creará el archivo",
        Text::CopyLine => "Copiar línea",
        Text::RcEditFailed => {
            "Rustle no pudo cambiar este archivo. Copia la línea y pégala al final tú mismo."
        }
        Text::RcUpdated => "Archivos de inicio actualizados",
        Text::JobOptions => "Opciones de la tarea",
        Text::RunJob => "Ejecutar",
        Text::EditJob => "Editar tarea",
        Text::DeleteJobTitle => "¿Borrar esta tarea?",
        Text::DeleteJobBody => "Se borran la tarea y su historial de ejecuciones.",
        Text::NeverRun => "Nunca se ejecutó",
        Text::JobSteps => "Pasos",
        Text::AddStep => "Añadir paso",
        Text::IfItFails => "Si falla",
        Text::PolicyStop => "Detener",
        Text::PolicyContinue => "Continuar",
        Text::PolicyRetry => "Reintentar",
        Text::RetryTimes => "veces",
        Text::MoveUp => "Subir",
        Text::MoveDown => "Bajar",
        Text::RemoveStep => "Quitar paso",
        Text::JobVariables => "Variables",
        Text::JobVariablesHint => "Se piden cada vez que la tarea se ejecuta.",
        Text::DefaultValue => "Valor por defecto",
        Text::SecretVariable => "Secreto",
        Text::SecretHint => "Se pide cada vez y nunca se guarda.",
        Text::JobFolder => "Carpeta",
        Text::JobFolderPlaceholder => "Carpeta personal",
        Text::JobEnvironment => "Entorno",
        Text::AddEnvVar => "Añadir variable",
        Text::RemoveEnvVar => "Quitar variable",
        Text::EnvNamePlaceholder => "NOMBRE",
        Text::EnvValuePlaceholder => "valor",
        Text::JobRunIn => "Ejecutar en",
        Text::ModeVisible => "Una sesión",
        Text::ModeBackground => "Segundo plano",
        Text::SummaryVisible => "Abre una sesión",
        Text::SummaryBackground => "En segundo plano",
        Text::JobNamePlaceholder => "Desplegar staging",
        Text::StepPlaceholder => "npm run build",
        Text::JobSaveFailed => "No se pudo guardar la tarea",
        Text::JobDeleteFailed => "No se pudo borrar la tarea",
        Text::JobsReadFailed => "No se pudieron leer las tareas",
        Text::JobRuns => "Ejecuciones",
        Text::NoRunsYet => "Aún no hay ejecuciones",
        Text::JobSchedule => "Programación",
        Text::WithFailures => "Terminó con fallos",
        Text::Paused => "En pausa",
        Text::RunAgain => "Ejecutar de nuevo",
        Text::PauseRun => "Pausar",
        Text::ResumeRun => "Reanudar",
        Text::StopRun => "Detener",
        Text::OpenRun => "Abrir",
        Text::RunStarting => "Iniciando…",
        Text::RunStopping => "Deteniendo…",
        Text::Succeeded => "Completada",
        Text::RunStopped => "Detenida",
        Text::CouldNotStart => "No pudo empezar",
        Text::Interrupted => "Interrumpida",
        Text::Skipped => "Omitida",
        Text::LastRun => "Última ejecución",
        Text::PlayBody => "Completa los valores de esta ejecución.",
        Text::SecretNotSaved => "Secreto · no se guarda",
        Text::ShortSecret => "Con menos de 4 caracteres no se oculta en el registro",
        Text::StopJobTitle => "¿Detener la tarea?",
        Text::StopAndClose => "Detener y cerrar",
        Text::KeepRunning => "Seguir en segundo plano",
        Text::QuitRunningTitle => "¿Detener las tareas en marcha?",
        Text::StopAndQuit => "Detener y salir",
        Text::DeleteRunningJobBody => {
            "Esta tarea está en marcha. Rustle la detiene y después borra la tarea y su historial de ejecuciones."
        }
        Text::EnvNotCaptured => {
            "Rustle no pudo leer el entorno de tu shell; esta ejecución usa el de Rustle."
        }
        Text::RunStartFailed => "No se pudo iniciar la tarea",
        Text::RunHistory => "Historial",
        Text::ClearRuns => "Borrar…",
        Text::ClearRunsTitle => "¿Borrar el historial de esta tarea?",
        Text::DeleteRunTitle => "¿Borrar esta ejecución?",
        Text::DeleteRunBody => "Rustle borra de este Mac esta ejecución y su salida.",
        Text::RunDeleteFailed => "No se pudo borrar del historial de ejecuciones",
        Text::RunLogFailed => "No se pudo abrir el registro de esta ejecución",
        Text::RunOptions => "Opciones de la ejecución",
        Text::TriggerManual => "Manual",
        Text::TriggerScheduled => "Programada",
        Text::SkipClosed => "Rustle estaba cerrado",
        Text::SkipAsleep => "El Mac estaba en reposo",
        Text::SkipBusy => "La ejecución anterior seguía en marcha",
        Text::OutputNotKept => {
            "La salida anterior no se guardó: esta ejecución llegó a su límite de 10 MB"
        }
        Text::OutputMissing => "No se guardó la salida de este paso",
        Text::StepNotRun => "Este paso no se ejecutó",
        Text::ScheduleOff => "No",
        Text::ScheduleEvery => "Cada",
        Text::ScheduleCron => "Cron",
        Text::UnitMinutes => "minutos",
        Text::UnitHours => "horas",
        Text::UnitDays => "días",
        Text::CronHint => {
            "minuto · hora · día · mes · día de la semana; p. ej. 0 9 * * 1-5 corre de lunes a viernes a las 09:00"
        }
        Text::NextRun => "Próxima ejecución",
        Text::CronPlaceholder => "0 9 * * 1-5",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_first_supported_language() {
        let tags = |list: &[&str]| list.iter().map(|tag| tag.to_string()).collect::<Vec<_>>();
        assert_eq!(
            Language::from_preferred(&tags(&["es-CO", "en-US"])),
            Language::Es
        );
        assert_eq!(
            Language::from_preferred(&tags(&["fr-FR", "en-GB"])),
            Language::En
        );
        assert_eq!(Language::from_preferred(&tags(&["pt-BR"])), Language::En);
        assert_eq!(Language::from_preferred(&[]), Language::En);
        assert_eq!(Language::from_tag("ES_419"), Some(Language::Es));
    }

    #[test]
    fn preference_resolution() {
        let system = vec!["es-ES".to_string()];
        assert_eq!(LanguagePreference::System.resolve(&system), Language::Es);
        assert_eq!(
            LanguagePreference::Fixed(Language::En).resolve(&system),
            Language::En
        );
    }

    #[test]
    fn catalogs_have_no_empty_entries() {
        for language in Language::ALL {
            assert!(!text(language, Text::TabSessions).is_empty());
            assert!(!text(language, Text::Connected).is_empty());
        }
        assert_ne!(
            text(Language::En, Text::Cancel),
            text(Language::Es, Text::Cancel)
        );
    }
}
