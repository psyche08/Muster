//! The apps that need code, one line each. An app without a line is driven
//! by its profile alone.

use super::AppDriver;
use crate::model::Provider;

pub(super) static DRIVERS: [(Provider, &dyn AppDriver); 5] = [
    (crate::codex::PROVIDER, &crate::codex::DRIVER),
    (crate::claude::PROVIDER, &crate::claude::DRIVER),
    (crate::catdesk::PROVIDER, &crate::catdesk::DRIVER),
    (crate::deepseek::PROVIDER, &crate::deepseek::DRIVER),
    (crate::orca_ide::PROVIDER, &crate::orca_ide::DRIVER),
];
