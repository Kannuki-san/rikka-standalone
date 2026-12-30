use std::path::PathBuf;

use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum AndroidCommand {
    #[command(about = "Download Android and make it ready for apps")]
    Prepare,

    #[command(about = "Show whether Android is ready and which one it is")]
    Status,

    #[command(about = "List apps")]
    Apps,

    #[command(about = "Install or update an app")]
    Install {
        #[arg(required = true, value_name = "FILE", help = "APK files")]
        files: Vec<PathBuf>,
    },

    #[command(about = "Remove an app and all it has stored")]
    Remove {
        #[arg(help = "App, as `apps` lists it")]
        app: String,
    },

    #[command(about = "Open an app, or files in it")]
    Open {
        #[arg(help = "App, as `apps` lists it")]
        app: String,
        #[arg(value_name = "FILE", help = "Files the app opens")]
        files: Vec<PathBuf>,
    },

    #[command(about = "Open an address in the app that is for it")]
    OpenAddress { address: String },

    #[command(about = "List what an app asks for")]
    Permissions {
        #[arg(help = "App, as `apps` lists it")]
        app: String,
    },

    #[command(about = "Let an app do something")]
    Allow {
        #[arg(help = "App, as `apps` lists it")]
        app: String,
        #[arg(help = "Permission, as `permissions` lists it")]
        permission: String,
    },

    #[command(about = "Let an app do something no longer")]
    Deny {
        #[arg(help = "App, as `apps` lists it")]
        app: String,
        #[arg(help = "Permission, as `permissions` lists it")]
        permission: String,
    },

    #[command(about = "End an app, or all of them")]
    Stop {
        #[arg(help = "App, as `apps` lists it")]
        app: Option<String>,
    },

    #[command(about = "Add the Play Store with Google services")]
    AddGoogleServices {
        #[arg(long, help = "Add microG, which stands in for them, or update it")]
        microg: bool,
    },

    #[command(about = "Remove Google services or microG with all accounts")]
    RemoveGoogleServices,

    #[command(
        about = "Print the ID to register this device with, at google.com/android/uncertified"
    )]
    GoogleDevice,

    #[command(about = "Print the folder with what apps have stored")]
    Folder,
}
