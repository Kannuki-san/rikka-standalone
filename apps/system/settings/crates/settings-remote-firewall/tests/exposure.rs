use rikka_nix::{Document, Module};
use settings_remote_firewall::{Exposure, Firewall};

const TAILNET: &str = "networking.firewall.interfaces.tailscale0.allowedUDPPorts";
const EVERYWHERE: &str = "networking.firewall.allowedUDPPorts";

const OFF: Exposure = Exposure {
    enabled: false,
    port: 47900,
    tailscale: true,
    network: false,
};
const TAILNET_ONLY: Exposure = Exposure {
    enabled: true,
    ..OFF
};
const NETWORK: Exposure = Exposure {
    network: true,
    ..TAILNET_ONLY
};
const LOOPBACK_ONLY: Exposure = Exposure {
    tailscale: false,
    ..TAILNET_ONLY
};

fn ports(document: &Document, path: &str) -> Vec<i64> {
    document
        .get::<Vec<i64>>(path)
        .expect("the list reads")
        .unwrap_or_default()
}

fn aligned(exposure: Exposure) -> Document {
    let mut document = Module::Desktop.blank();
    exposure
        .align(OFF, &mut document)
        .expect("the ports are written");
    document
}

#[test]
fn the_firewall_follows_every_change_and_keeps_foreign_ports() {
    let moved = Exposure {
        port: 50000,
        ..NETWORK
    };
    let steps: [(Exposure, &[i64], &[i64]); 6] = [
        (TAILNET_ONLY, &[47900], &[22]),
        (NETWORK, &[47900], &[22, 47900]),
        (moved, &[50000], &[22, 50000]),
        (NETWORK, &[47900], &[22, 47900]),
        (LOOPBACK_ONLY, &[], &[22]),
        (OFF, &[], &[22]),
    ];

    let mut document = Module::Desktop.blank();
    document.include(EVERYWHERE, 22).expect("it writes");
    let untouched = document.to_string();
    let mut previous = OFF;
    for (exposure, tailnet, everywhere) in steps {
        exposure
            .align(previous, &mut document)
            .expect("the ports are written");
        assert_eq!(ports(&document, TAILNET), tailnet, "{exposure:?}");
        assert_eq!(ports(&document, EVERYWHERE), everywhere, "{exposure:?}");
        rikka_test_nixfmt::assert_formatted(&document.to_string());
        previous = exposure;
    }
    assert_eq!(
        document.to_string(),
        untouched,
        "turning it off leaves nothing behind"
    );
}

#[test]
fn the_state_compares_the_settings_with_saved_and_edited_firewalls() {
    let cases = [
        (OFF, OFF, OFF, Firewall::Settled),
        (LOOPBACK_ONLY, OFF, OFF, Firewall::Settled),
        (NETWORK, NETWORK, NETWORK, Firewall::Settled),
        (TAILNET_ONLY, OFF, TAILNET_ONLY, Firewall::Waiting),
        (OFF, NETWORK, OFF, Firewall::Waiting),
        (TAILNET_ONLY, OFF, OFF, Firewall::Blocked),
        (NETWORK, TAILNET_ONLY, TAILNET_ONLY, Firewall::Blocked),
        (OFF, TAILNET_ONLY, TAILNET_ONLY, Firewall::Lingering),
        (TAILNET_ONLY, NETWORK, NETWORK, Firewall::Lingering),
    ];
    for (exposure, saved, edited, expected) in cases {
        assert_eq!(
            exposure.firewall(&aligned(saved), &aligned(edited)),
            expected,
            "{exposure:?} with {saved:?} saved and {edited:?} edited"
        );
    }
}
