use std::fs;
use std::path::Path;

use rikka_nt_home::{Drive, Software};

use crate::error::{At, Error, Result};
use crate::target::Target;

/// What a component is needed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    VisualCpp,
    DotNet,
    Games,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::VisualCpp, Self::DotNet, Self::Games];
}

/// Something its maker offers for programs that count on it but do not bring
/// it along.
#[derive(Debug, PartialEq, Eq)]
pub struct Component {
    /// What commands call it.
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    /// Whether every Windows gets it, for so many programs count on it.
    pub is_standard: bool,
    installers: &'static [Installer],
    mark: Mark,
    pub(crate) restart_code: Option<i32>,
}

#[derive(Debug, PartialEq, Eq)]
enum Mark {
    Software(&'static [&'static str]),
    File(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
struct Installer {
    url: &'static str,
    file: &'static str,
    arguments: &'static [&'static str],
    then: Option<(&'static str, &'static [&'static str])>,
}

const fn installer(
    url: &'static str,
    file: &'static str,
    arguments: &'static [&'static str],
) -> Installer {
    Installer {
        url,
        file,
        arguments,
        then: None,
    }
}

const QUIETLY: &[&str] = &["/install", "/quiet", "/norestart"];
const UNPACKED: &str = "unpacked";

static COMPONENTS: [Component; 12] = [
    Component {
        id: "vcredist-2022",
        name: "Visual C++ 2015–2022",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://aka.ms/vs/17/release/vc_redist.x64.exe",
                "vc_redist.x64.exe",
                QUIETLY,
            ),
            installer(
                "https://aka.ms/vs/17/release/vc_redist.x86.exe",
                "vc_redist.x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2015-2022", "Microsoft Visual C++ v14"]),
        restart_code: None,
    },
    Component {
        id: "vcredist-2013",
        name: "Visual C++ 2013",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://aka.ms/highdpimfc2013x64enu",
                "vcredist_x64.exe",
                QUIETLY,
            ),
            installer(
                "https://aka.ms/highdpimfc2013x86enu",
                "vcredist_x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2013"]),
        restart_code: None,
    },
    Component {
        id: "vcredist-2012",
        name: "Visual C++ 2012",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://download.microsoft.com/download/1/6/B/16B06F60-3B20-4FF2-B699-5E9B7962F9AE/VSU_4/vcredist_x64.exe",
                "vcredist_x64.exe",
                QUIETLY,
            ),
            installer(
                "https://download.microsoft.com/download/1/6/B/16B06F60-3B20-4FF2-B699-5E9B7962F9AE/VSU_4/vcredist_x86.exe",
                "vcredist_x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2012"]),
        restart_code: None,
    },
    Component {
        id: "vcredist-2010",
        name: "Visual C++ 2010",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://download.microsoft.com/download/1/6/5/165255E7-1014-4D0A-B094-B6A430A6BFFC/vcredist_x64.exe",
                "vcredist_x64.exe",
                &["/q", "/norestart"],
            ),
            installer(
                "https://download.microsoft.com/download/1/6/5/165255E7-1014-4D0A-B094-B6A430A6BFFC/vcredist_x86.exe",
                "vcredist_x86.exe",
                &["/q", "/norestart"],
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2010"]),
        restart_code: None,
    },
    Component {
        id: "vcredist-2008",
        name: "Visual C++ 2008",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://download.microsoft.com/download/5/D/8/5D8C65CB-C849-4025-8E95-C3966CAFD8AE/vcredist_x64.exe",
                "vcredist_x64.exe",
                &["/q"],
            ),
            installer(
                "https://download.microsoft.com/download/5/D/8/5D8C65CB-C849-4025-8E95-C3966CAFD8AE/vcredist_x86.exe",
                "vcredist_x86.exe",
                &["/q"],
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2008"]),
        restart_code: None,
    },
    Component {
        id: "vcredist-2005",
        name: "Visual C++ 2005",
        category: Category::VisualCpp,
        is_standard: true,
        installers: &[
            installer(
                "https://download.microsoft.com/download/8/B/4/8B42259F-5D70-43F4-AC2E-4B208FD8D66A/vcredist_x64.EXE",
                "vcredist_x64.exe",
                &["/Q"],
            ),
            installer(
                "https://download.microsoft.com/download/8/B/4/8B42259F-5D70-43F4-AC2E-4B208FD8D66A/vcredist_x86.EXE",
                "vcredist_x86.exe",
                &["/Q"],
            ),
        ],
        mark: Mark::Software(&["Microsoft Visual C++ 2005"]),
        restart_code: None,
    },
    Component {
        id: "dotnet-desktop-10",
        name: ".NET Desktop Runtime 10",
        category: Category::DotNet,
        is_standard: true,
        installers: &[
            installer(
                "https://aka.ms/dotnet/10.0/windowsdesktop-runtime-win-x64.exe",
                "windowsdesktop-runtime-x64.exe",
                QUIETLY,
            ),
            installer(
                "https://aka.ms/dotnet/10.0/windowsdesktop-runtime-win-x86.exe",
                "windowsdesktop-runtime-x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Windows Desktop Runtime 10."]),
        restart_code: None,
    },
    Component {
        id: "dotnet-desktop-8",
        name: ".NET Desktop Runtime 8",
        category: Category::DotNet,
        is_standard: true,
        installers: &[
            installer(
                "https://aka.ms/dotnet/8.0/windowsdesktop-runtime-win-x64.exe",
                "windowsdesktop-runtime-x64.exe",
                QUIETLY,
            ),
            installer(
                "https://aka.ms/dotnet/8.0/windowsdesktop-runtime-win-x86.exe",
                "windowsdesktop-runtime-x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Windows Desktop Runtime - 8."]),
        restart_code: None,
    },
    Component {
        id: "dotnet-desktop-6",
        name: ".NET Desktop Runtime 6",
        category: Category::DotNet,
        is_standard: false,
        installers: &[
            installer(
                "https://aka.ms/dotnet/6.0/windowsdesktop-runtime-win-x64.exe",
                "windowsdesktop-runtime-x64.exe",
                QUIETLY,
            ),
            installer(
                "https://aka.ms/dotnet/6.0/windowsdesktop-runtime-win-x86.exe",
                "windowsdesktop-runtime-x86.exe",
                QUIETLY,
            ),
        ],
        mark: Mark::Software(&["Microsoft Windows Desktop Runtime - 6."]),
        restart_code: None,
    },
    Component {
        id: "directx",
        name: "DirectX (June 2010)",
        category: Category::Games,
        is_standard: true,
        installers: &[Installer {
            url: "https://download.microsoft.com/download/8/4/A/84A35BF1-DAFE-4AE8-82AF-AD2AE20B6B14/directx_Jun2010_redist.exe",
            file: "directx_redist.exe",
            arguments: &["/Q"],
            then: Some(("DXSETUP.exe", &["/silent"])),
        }],
        mark: Mark::File("C:\\Windows\\SysWOW64\\d3dx9_43.dll"),
        restart_code: None,
    },
    Component {
        id: "xna",
        name: "XNA Framework 4.0",
        category: Category::Games,
        is_standard: false,
        installers: &[installer(
            "https://download.microsoft.com/download/A/C/2/AC2C903B-E6E8-42C2-9FD7-BEBAC362A930/xnafx40_redist.msi",
            "xnafx40_redist.msi",
            &["/qn", "/norestart"],
        )],
        mark: Mark::Software(&["Microsoft XNA Framework Redistributable 4.0"]),
        restart_code: None,
    },
    Component {
        id: "physx",
        name: "NVIDIA PhysX",
        category: Category::Games,
        is_standard: false,
        installers: &[installer(
            "https://us.download.nvidia.com/Windows/9.23.1019/PhysX_9.23.1019_SystemSoftware.exe",
            "PhysX_SystemSoftware.exe",
            &["/s"],
        )],
        mark: Mark::Software(&["NVIDIA PhysX"]),
        restart_code: Some(1),
    },
];

impl Component {
    #[must_use]
    pub fn all() -> &'static [Self] {
        &COMPONENTS
    }

    #[must_use]
    pub fn named(id: &str) -> Option<&'static Self> {
        COMPONENTS.iter().find(|component| component.id == id)
    }

    /// Whether it is there, along with some software.
    #[must_use]
    pub fn is_installed(&self, drive: &Drive, software: &[Software]) -> bool {
        match self.mark {
            Mark::Software(names) => software
                .iter()
                .any(|known| names.iter().any(|name| known.name.starts_with(name))),
            Mark::File(path) => drive.host_path(path).is_some_and(|path| path.is_file()),
        }
    }

    pub(crate) fn standard() -> impl Iterator<Item = &'static Self> {
        COMPONENTS.iter().filter(|component| component.is_standard)
    }

    pub(crate) fn fetch(&self, folder: &Path, drive: &Drive) -> Result<Vec<Target>> {
        let mut targets = Vec::new();
        for (index, installer) in self.installers.iter().enumerate() {
            let folder = folder.join(index.to_string());
            fs::create_dir_all(&folder).at(&folder)?;
            let file = folder.join(installer.file);
            rikka_net::download_with(installer.url, &file)
                .spawn()
                .join()
                .map_err(|source| Error::Download {
                    name: self.name,
                    source,
                })?;
            let mut arguments: Vec<String> = { installer.arguments.iter() }
                .map(|argument| (*argument).to_owned())
                .collect();
            if let Some((program, own)) = installer.then {
                let unpacked = folder.join(UNPACKED);
                arguments.push(format!("/T:{}", drive.windows_path(&unpacked)));
                targets.push(Target::of_file(drive, &file, arguments)?);
                let own = own.iter().map(|argument| (*argument).to_owned());
                targets.push(Target {
                    program: drive.windows_path(&unpacked.join(program)),
                    arguments: own.collect(),
                    folder: Some(folder),
                });
            } else {
                targets.push(Target::of_file(drive, &file, arguments)?);
            }
        }
        Ok(targets)
    }
}
