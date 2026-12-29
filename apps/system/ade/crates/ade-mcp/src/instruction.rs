use std::fmt;

use crate::docs::docs;
use crate::hub::Hub;
use crate::server_status::ServerStatus;

pub(crate) fn instruction(hub: &Hub) -> String {
    let docs = docs();
    let listed = fmt::from_fn(|out| {
        for standing in hub.statuses() {
            if standing.is_connected() {
                writeln!(out, "{}", line(&standing))?;
            } else if standing.needs_sign_in() {
                writeln!(
                    out,
                    "- {}: waiting for the person to sign in (`sign_in`)",
                    standing.server()
                )?;
            } else if !standing.wanted_secrets().is_empty() {
                writeln!(
                    out,
                    "- {}: waiting for the person to enter {} in the MCP settings",
                    standing.server(),
                    standing.wanted_secrets().join(", ")
                )?;
            }
        }
        Ok(())
    })
    .to_string();

    let mut facts = docs.facts.clone();
    facts.set(
        "servers",
        match listed.is_empty() {
            true => "No server is connected now.".to_owned(),
            false => format!("Connected now:\n{}", listed.trim_end()),
        },
    );
    docs.servers
        .body(&facts)
        .expect("MCP servers prompt should only reference supplied facts")
}

pub(crate) fn lent(hub: &Hub) -> Option<String> {
    let connected: Vec<String> = hub
        .statuses()
        .iter()
        .filter(|standing| standing.is_connected())
        .map(line)
        .collect();
    if connected.is_empty() {
        return None;
    }
    let docs = docs();
    let mut facts = docs.facts.clone();
    facts.set("servers", connected.join("\n"));
    Some(
        docs.lent
            .body(&facts)
            .expect("lent MCP servers prompt should only reference supplied facts"),
    )
}

fn line(standing: &ServerStatus) -> String {
    let marked = match standing.offers_resources() {
        true => " *resources*",
        false => "",
    };
    match standing.title() {
        Some(title) => format!("- {}: {title}{marked}", standing.server()),
        None => format!("- {}{marked}", standing.server()),
    }
}
