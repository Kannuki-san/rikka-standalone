use rikka_nix::{Caches, FlakeKind, FlakeRef};

const EZKEA: Cache = Cache(
    "https://ezkea.cachix.org",
    "ezkea.cachix.org-1:ioBmUbJTZIKsHmWWXPe1FSFbeVe+afhfgqgTSNd34eI=",
);
const NIX_GAMING: Cache = Cache(
    "https://nix-gaming.cachix.org",
    "nix-gaming.cachix.org-1:nbjlureqMbRAxR1gJ/f3hxemL9svXaZF/Ees8vCUUs4=",
);
const NIX_CITIZEN: Cache = Cache(
    "https://nix-citizen.cachix.org",
    "nix-citizen.cachix.org-1:lPMkWc2X8XD4/7YPEEwXKKBg+SVbYTVrAaLA2wQTKCo=",
);
const NIX_COMMUNITY: Cache = Cache(
    "https://nix-community.cachix.org",
    "nix-community.cachix.org-1:mB9FSh9qf2dCimDSUo8Zy7bkq5CX+/rkCWyvRCYg3Fs=",
);
const LANTIAN: Cache = Cache(
    "https://cache.lantian.pub/lantian",
    "lantian:WVGO7vsRMSEN+h7Lp7kv6SAmrkEXgUGbbXm7jMDjBuQ=",
);
const CHAOTIC: Cache = Cache(
    "https://nyx-cache.chaotic.cx",
    "nyx-cache.chaotic.cx:dJxTrgMC3V3cFfyIiBQDQorG6k1LsqurH/srpMSq7qk=",
);
const NUMTIDE: Cache = Cache(
    "https://cache.numtide.com",
    "niks3.numtide.com-1:DTx8wZduET09hRmMtKdQDxNNthLQETkc/yaX7M4qK0g=",
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cache(&'static str, &'static str);

/// A repository Rikka vouches for, with the keys its publisher signs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recommended {
    pub name: &'static str,
    pub title: &'static str,
    pub kind: FlakeKind,
    reference: &'static str,
    cache: Option<Cache>,
}

pub const RECOMMENDED: [Recommended; 11] = [
    plain(
        "aagl",
        "An Anime Game Launcher",
        "github:ezKEa/aagl-gtk-on-nix",
        Some(EZKEA),
    ),
    plain(
        "nix-gaming",
        "nix-gaming",
        "github:fufexan/nix-gaming",
        Some(NIX_GAMING),
    ),
    Recommended {
        name: "nur",
        title: "Nix User Repository",
        kind: FlakeKind::Nur,
        reference: "github:nix-community/NUR",
        cache: None,
    },
    plain(
        "zen-browser",
        "Zen Browser",
        "github:0xc000022070/zen-browser-flake",
        None,
    ),
    plain(
        "llm-agents",
        "LLM Agents",
        "github:numtide/llm-agents.nix",
        Some(NUMTIDE),
    ),
    plain(
        "spicetify",
        "Spicetify",
        "github:Gerg-L/spicetify-nix",
        None,
    ),
    plain(
        "nix-citizen",
        "Nix Citizen",
        "github:LovingMelody/nix-citizen",
        Some(NIX_CITIZEN),
    ),
    plain(
        "nixpkgs-xr",
        "nixpkgs-xr",
        "github:nix-community/nixpkgs-xr",
        Some(NIX_COMMUNITY),
    ),
    plain(
        "cachyos-kernel",
        "CachyOS Kernel",
        "github:xddxdd/nix-cachyos-kernel/release",
        Some(LANTIAN),
    ),
    plain(
        "chaotic-nyx",
        "Chaotic's Nyx",
        "github:chaotic-cx/nyx/nyxpkgs-unstable",
        Some(CHAOTIC),
    ),
    plain(
        "nixos-hardware",
        "NixOS Hardware",
        "github:NixOS/nixos-hardware",
        None,
    ),
];

const fn plain(
    name: &'static str,
    title: &'static str,
    reference: &'static str,
    cache: Option<Cache>,
) -> Recommended {
    Recommended {
        name,
        title,
        kind: FlakeKind::Plain,
        reference,
        cache,
    }
}

impl Recommended {
    #[must_use]
    pub fn of(reference: &FlakeRef) -> Option<&'static Self> {
        RECOMMENDED
            .iter()
            .find(|entry| entry.reference().is_same_repository(reference))
    }

    #[must_use]
    pub fn reference(&self) -> FlakeRef {
        FlakeRef::parse(self.reference).expect("recommended references are valid")
    }

    #[must_use]
    pub fn caches(&self) -> Caches {
        self.cache
            .map(|Cache(address, key)| (address.to_owned(), [key.to_owned()].into()))
            .into_iter()
            .collect()
    }

    /// Whether every cache a repository asks for is one Rikka vouches for.
    #[must_use]
    pub fn vouches_for(&self, asked: &Caches) -> bool {
        let known = self.caches();
        asked.iter().all(|(address, keys)| {
            known
                .get(address)
                .is_some_and(|vouched| keys.is_subset(vouched))
        })
    }
}
