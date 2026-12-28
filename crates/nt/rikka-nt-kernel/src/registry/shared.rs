use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::Key;

const NARROW: &str = "WOW6432Node";
const SOFTWARE: &str = "\\REGISTRY\\MACHINE\\SOFTWARE";

const SHARED: [&str; 45] = [
    "Clients",
    "Microsoft\\COM3",
    "Microsoft\\Cryptography\\Calais\\Current",
    "Microsoft\\Cryptography\\Calais\\Readers",
    "Microsoft\\Cryptography\\Services",
    "Microsoft\\CTF\\SystemShared",
    "Microsoft\\CTF\\TIP",
    "Microsoft\\DFS",
    "Microsoft\\Driver Signing",
    "Microsoft\\EnterpriseCertificates",
    "Microsoft\\EventSystem",
    "Microsoft\\MSMQ",
    "Microsoft\\Non-Driver Signing",
    "Microsoft\\Notepad\\DefaultFonts",
    "Microsoft\\Ole",
    "Microsoft\\RAS",
    "Microsoft\\Rpc",
    "Microsoft\\Shared Tools\\MSInfo",
    "Microsoft\\SystemCertificates",
    "Microsoft\\TermServLicensing",
    "Microsoft\\Transaction Server",
    "Microsoft\\Windows\\CurrentVersion\\Control Panel\\Cursors\\Schemes",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\AutoplayHandlers",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\DriveIcons",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\KindMap",
    "Microsoft\\Windows\\CurrentVersion\\Group Policy",
    "Microsoft\\Windows\\CurrentVersion\\Policies",
    "Microsoft\\Windows\\CurrentVersion\\PreviewHandlers",
    "Microsoft\\Windows\\CurrentVersion\\Setup",
    "Microsoft\\Windows\\CurrentVersion\\Telephony\\Locations",
    "Microsoft\\Windows NT\\CurrentVersion\\Console",
    "Microsoft\\Windows NT\\CurrentVersion\\FontDpi",
    "Microsoft\\Windows NT\\CurrentVersion\\FontLink",
    "Microsoft\\Windows NT\\CurrentVersion\\FontMapper",
    "Microsoft\\Windows NT\\CurrentVersion\\Fonts",
    "Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes",
    "Microsoft\\Windows NT\\CurrentVersion\\Gre_Initialize",
    "Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options",
    "Microsoft\\Windows NT\\CurrentVersion\\LanguagePack",
    "Microsoft\\Windows NT\\CurrentVersion\\NetworkCards",
    "Microsoft\\Windows NT\\CurrentVersion\\Perflib",
    "Microsoft\\Windows NT\\CurrentVersion\\Ports",
    "Microsoft\\Windows NT\\CurrentVersion\\ProfileList",
    "Microsoft\\Windows NT\\CurrentVersion\\Time Zones",
    "RegisteredApplications",
];

pub(super) fn link(software: &Arc<Key>) -> Result<(), NtStatus> {
    let Some(narrow) = software.subkey(NARROW)? else {
        return Ok(());
    };
    if narrow.subkey("Classes")?.is_none() {
        let target = format!("{SOFTWARE}\\Classes\\{NARROW}");
        narrow.add("Classes", Some(target));
    }
    for path in SHARED.iter().chain(&["Policies"]) {
        link_one(&narrow, path)?;
    }
    Ok(())
}

fn link_one(narrow: &Arc<Key>, path: &str) -> Result<(), NtStatus> {
    let (parents, last) = path.rsplit_once('\\').unwrap_or(("", path));
    let mut at = narrow.clone();
    for name in parents.split('\\').filter(|name| !name.is_empty()) {
        at = match at.subkey(name)? {
            Some(known) => known,
            None => at.add(name, None),
        };
    }
    if at.subkey(last)?.is_none() {
        at.add(last, Some(format!("{SOFTWARE}\\{path}")));
    }
    Ok(())
}
