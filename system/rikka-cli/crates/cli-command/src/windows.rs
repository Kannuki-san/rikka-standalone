use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum WindowsCommand {
    #[command(about = "Download Windows from Microsoft and make it ready for programs")]
    Prepare {
        #[arg(
            long,
            value_name = "TAG",
            help = "Language, such as ja-JP; by default that of the session"
        )]
        language: Option<String>,
    },

    #[command(about = "Show whether Windows is ready and which one it is")]
    Status,

    #[command(about = "List programs")]
    Programs,

    #[command(about = "Run a program, installer, shortcut or script, and record it")]
    Run {
        #[arg(
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PROGRAM",
            help = "File, or --program <id>, --tool <name>, --component <name>, --command <line>, --link <address>, --startup, --prepare"
        )]
        invocation: Vec<String>,
    },

    #[command(about = "Open a web or mail address of a Windows program in the desktop")]
    Open {
        #[arg(help = "Address that starts with http, https or mailto")]
        address: String,
    },

    #[command(about = "Run a program in this terminal")]
    Exec {
        #[arg(
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PROGRAM"
        )]
        program: Vec<String>,
    },

    #[command(about = "List running processes")]
    Processes,

    #[command(about = "End all Windows programs")]
    Stop,

    #[command(about = "List installed software")]
    Software,

    #[command(about = "Remove installed software")]
    Remove {
        #[arg(help = "Software, as `software` lists it")]
        id: String,
    },

    #[command(about = "List what programs may count on and Windows does not bring along")]
    Components,

    #[command(about = "Download and install a component")]
    Add {
        #[arg(help = "Component, as `components` lists it")]
        component: String,
    },

    #[command(about = "Print the folder of drive C:")]
    Folder,

    #[command(about = "Remove all programs and files of drive C: and start afresh")]
    Reset,
}
