// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The authorization check point (docs/assurance/privilege-separation.md, "Seam").
//!
//! Every console request, from the browser, a native app or the command line, is mapped to
//! one [Capability] and checked here before its handler runs; every privileged operation is
//! checked again (as [Capability] of the operation) before it is sent to tbase-privd.
//!
//! Today there is one kind of caller: whoever holds the shared pairing token, and the
//! console's own background tasks. Both may do everything, so [PairedTokenPolicy] allows
//! all. The identity model for several users and groups (key-centric identity, delegation,
//! attestations) is a separate design; it plugs in here by producing a [Principal] with a
//! verified key id and attestations, and a [Policy] that decides on them. Nothing in the
//! handlers or in tbase-privd needs to change when it does.

use std::collections::BTreeMap;

/// How the caller reached the console. Informational (audit, views); never a credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Browser,
    NativeApp,
    Cli,
    /// The console's own timers and background work (auto-mount on attach, AoIP profile).
    Internal,
}

/// How the caller proved who it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authn {
    /// The shared pairing token (today's console).
    PairingToken,
    /// A session bound to a key id after a verified challenge-response (not implemented yet).
    VerifiedKey { key_id: String },
    /// The console process itself.
    Service,
}

/// A statement about the caller made by some issuer (for example "member of group
/// operators", "may manage storage until <time>"). Only attestations whose signature a
/// verifier checked may be used by a policy; tbased has no verifier yet, so none are made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    pub issuer_key_id: String,
    pub claims: BTreeMap<String, String>,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub authn: Authn,
    pub client: Client,
    pub attestations: Vec<Attestation>,
}

impl Principal {
    pub fn paired(client: Client) -> Self {
        Principal {
            authn: Authn::PairingToken,
            client,
            attestations: Vec::new(),
        }
    }
    pub fn service() -> Self {
        Principal {
            authn: Authn::Service,
            client: Client::Internal,
            attestations: Vec::new(),
        }
    }
    /// A short, non-secret id for audit records ("token", "key:<id>", "service").
    pub fn audit_id(&self) -> String {
        let who = match &self.authn {
            Authn::PairingToken => "token".to_string(),
            Authn::VerifiedKey { key_id } => format!("key:{key_id}"),
            Authn::Service => "service".to_string(),
        };
        let via = match self.client {
            Client::Browser => "browser",
            Client::NativeApp => "app",
            Client::Cli => "cli",
            Client::Internal => "internal",
        };
        format!("{who}/{via}")
    }
}

/// What a request does, coarse enough to be a stable policy vocabulary for every client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    /// Read status, meters, library, settings.
    View,
    /// Play, stop, choose sounds and scenes, change levels.
    Perform,
    /// Change settings, routing, EQ, presets, MIDI maps.
    Configure,
    /// Register, mount, eject, check or repair drives.
    ManageStorage,
    /// Add or remove network shares and their credentials.
    ManageLibrary,
    /// Switch system services (SSH, AirPlay receiver, PTP, EEE).
    ManageServices,
    /// Flash firmware on attached boards.
    Firmware,
    /// Install or roll back software updates; restart the console.
    Update,
    /// Pairing and access management.
    Access,
}

impl Capability {
    /// Map an API request to its capability. Unknown POSTs count as Configure; unknown
    /// GETs as View. Paths may carry the /api/v1 prefix or not.
    pub fn for_request(method: &str, path: &str) -> Capability {
        let p = path.strip_prefix("/api/v1").unwrap_or(path);
        let read = matches!(method, "GET" | "HEAD" | "OPTIONS");
        let under = |pre: &str| p == pre || p.starts_with(&format!("{pre}/"));
        if read {
            return Capability::View;
        }
        if under("/storage") {
            Capability::ManageStorage
        } else if under("/music/libraries") {
            Capability::ManageLibrary
        } else if under("/services") || under("/aoip") || under("/net") {
            Capability::ManageServices
        } else if under("/firmware") {
            Capability::Firmware
        } else if under("/updates") || under("/recovery") || under("/system") {
            Capability::Update
        } else if under("/pair") {
            Capability::Access
        } else if under("/music/play")
            || under("/music/control")
            || under("/music/queue")
            || under("/panic")
            || under("/master")
            || under("/audition")
            || under("/engines")
            || under("/scene")
            || under("/record")
        {
            Capability::Perform
        } else {
            Capability::Configure
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    pub capability: Capability,
    pub reason: String,
}

pub trait Policy: Send + Sync {
    fn decide(&self, who: &Principal, what: Capability) -> Result<(), Denied>;
}

/// Today's policy: the holder of the pairing token and the console itself may do all.
pub struct PairedTokenPolicy;

impl Policy for PairedTokenPolicy {
    fn decide(&self, who: &Principal, what: Capability) -> Result<(), Denied> {
        match who.authn {
            Authn::PairingToken | Authn::Service => Ok(()),
            // No verifier exists yet, so a key id cannot be trusted: refuse rather than guess.
            Authn::VerifiedKey { .. } => Err(Denied {
                capability: what,
                reason: "key-based sessions are not enabled on this unit".into(),
            }),
        }
    }
}

/// The single check point. Swap the policy here when the identity model lands.
pub fn authorize(who: &Principal, what: Capability) -> Result<(), Denied> {
    PairedTokenPolicy.decide(who, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_map_to_capabilities() {
        use Capability::*;
        assert_eq!(
            Capability::for_request("GET", "/api/v1/storage/drives"),
            View
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/storage/drives/abc/eject"),
            ManageStorage
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/services/ssh"),
            ManageServices
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/music/libraries/test"),
            ManageLibrary
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/music/control"),
            Perform
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/firmware/flash"),
            Firmware
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/recovery/rollback"),
            Update
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/settings"),
            Configure
        );
        assert_eq!(
            Capability::for_request("POST", "/api/v1/storagex"),
            Configure
        );
    }

    #[test]
    fn todays_policy() {
        assert!(authorize(
            &Principal::paired(Client::Browser),
            Capability::ManageServices
        )
        .is_ok());
        assert!(authorize(&Principal::paired(Client::NativeApp), Capability::Firmware).is_ok());
        assert!(authorize(&Principal::service(), Capability::ManageStorage).is_ok());
        let k = Principal {
            authn: Authn::VerifiedKey {
                key_id: "k1".into(),
            },
            client: Client::NativeApp,
            attestations: vec![],
        };
        assert!(authorize(&k, Capability::View).is_err());
        assert_eq!(k.audit_id(), "key:k1/app");
    }
}
