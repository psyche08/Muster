//! AX navigation for the split approval control (ADR 0006). Only the
//! final decision goes through the normal single-press delivery path.
use super::*;
use muster_agent::{control_guard, native_approval};

fn changed() -> Error {
    Error::Unavailable("Approval menu changed or could not be verified; no decision sent".into())
}

fn linked_menu(trigger: &Element) -> Option<Element> {
    if trigger.bool("AXExpanded") != Some(true) {
        return None;
    }
    let linked = Element::elements_of(&trigger.attribute("AXLinkedUIElements")?);
    let [menu] = linked.as_slice() else {
        return None;
    };
    Some(menu.clone())
}

impl NativeAppController {
    pub(super) async fn once_button(
        &self,
        interaction: &str,
        web: &Element,
        trigger: &Element,
        generation: u64,
    ) -> Result<Element, Error> {
        let spec = self
            .profile
            .controls()
            .approval_menu
            .as_ref()
            .ok_or_else(changed)?;
        let check = || {
            self.check_identity()?;
            if self.surface.lock().unwrap().web_area != *web
                || trigger.role() != "AXPopUpButton"
                || trigger.bool("AXEnabled") != Some(true)
                || names(trigger, trigger.role()).label() != spec.trigger
                || !approval_in_scope(self.profile, web, trigger)
                || self.input_generation() != generation
            {
                return Err(changed());
            }
            control_guard::check()
        };
        match trigger.bool("AXExpanded") {
            Some(false) => {
                check()?;
                trigger.press().map_err(|_| changed())?;
            }
            Some(true) => {}
            None => return Err(changed()),
        }
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(ECHO_POLL).await;
            check()?;
            let Some(link) = linked_menu(trigger) else {
                continue;
            };
            let observed = web.clone();
            let (tree, elements) = control_guard::spawn_blocking(move || {
                super::super::native_chat::approval_snapshot(&observed)
            })
            .await
            .map_err(|_| changed())?;
            let card = native_approval::observe(self.profile, &tree).ok_or_else(changed)?;
            {
                let shared = self.shared.lock().unwrap();
                if !shared.interaction.as_ref().is_some_and(|i| {
                    i.id == interaction && i.kind == "approval" && i.prompt == card.prompt
                }) || shared.options != card.targets(&tree, &elements)
                {
                    return Err(changed());
                }
            }
            let menu = card.menu.as_ref().ok_or_else(changed)?;
            let Some(index) = elements.iter().position(|e| *e == link) else {
                continue;
            };
            let Some(i) = menu.item(&tree, index) else {
                continue;
            };
            let button = &elements[i];
            check()?;
            if linked_menu(trigger).as_ref() != Some(&link)
                || !link.contains(button)
                || button.role() != "AXMenuItem"
                || self.input_generation() != generation
            {
                return Err(changed());
            }
            return Ok(button.clone());
        }
        Err(changed())
    }
}
