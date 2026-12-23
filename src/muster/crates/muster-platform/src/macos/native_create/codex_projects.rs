//! Recover the project action hidden under the collapsed Codex Projects heading.
use super::*;

fn section(button: &Element) -> Option<Element> {
    let heading = button.element("AXParent")?;
    let group = heading.element("AXParent")?;
    (heading.role() == "AXHeading" && group.role() == "AXGroup").then_some(group)
}

fn projects_heading(title: Option<&str>, description: Option<&str>) -> bool {
    title == Some("Projects") && matches!(description, None | Some("" | "Projects"))
}

pub(super) fn disclosure(tree: &[Element], expanded: bool) -> Result<Option<Element>, Error> {
    let Some(mode) =
        single(tree.iter().filter(|n| {
            n.role() == "AXPopUpButton" && label(n, "Switch mode, current mode: Codex")
        }))?
    else {
        return Ok(None);
    };
    let Some(nav) = mode
        .element("AXParent")
        .and_then(|n| n.element("AXParent"))
        .filter(|n| n.string("AXSubrole").as_deref() == Some("AXLandmarkNavigation"))
    else {
        return Ok(None);
    };
    single(
        tree.iter()
            .filter(|n| {
                n.role() == "AXButton"
                    && projects_heading(
                        n.string("AXTitle").as_deref(),
                        n.string("AXDescription").as_deref(),
                    )
                    && n.bool("AXEnabled") == Some(true)
                    && n.bool("AXExpanded") == Some(expanded)
                    && section(n).is_some_and(|group| nav.contains(&group))
            })
            .cloned(),
    )
}

pub(super) fn action(tree: &[Element], name: &str) -> Result<Option<Element>, Error> {
    let expected = format!("Start new chat in {name}");
    single(
        tree.iter()
            .filter(|n| {
                n.role() == "AXButton" && n.string("AXDescription").as_deref() == Some(&expected)
            })
            .cloned(),
    )
}

pub(super) async fn reveal_and_press(
    guard: &Guard,
    root: &Element,
    window: &Element,
    button: &Element,
    cwd: &Path,
    name: &str,
) -> Result<(), Error> {
    let checked = || {
        guard.check()?;
        let tree = nodes(window)?;
        if windows(root).as_slice() != std::slice::from_ref(window)
            || !safe_to_navigate(guard.profile, window, &tree)
        {
            return Err(conflict("Codex project window changed"));
        }
        Ok(tree)
    };
    let listed = || {
        codex_project_state()
            .and_then(|b| muster_agent::native_runtime::codex_sidebar_project(&b, cwd))
            .as_deref()
            == Some(name)
    };
    let before = checked()?;
    if disclosure(&before, false)?.as_ref() != Some(button)
        || action(&before, name)?.is_some()
        || !listed()
    {
        return Err(conflict("Codex Projects heading changed"));
    }
    let Some(tool) =
        muster_agent::ax_recovery::creation(guard.profile.provider(), before.len()).await
    else {
        return Err(unavailable("Codex project action is hidden"));
    };
    let fresh = checked()?;
    if disclosure(&fresh, false)?.as_ref() != Some(button)
        || action(&fresh, name)?.is_some()
        || !listed()
    {
        return Err(conflict("Codex Projects heading changed during recovery"));
    }
    log::info!("Native creation recovery tool={tool:?} projects_collapsed=true");
    guard.press(button)?;
    let result = codex_picker::until(
        || {
            let tree = checked()?;
            if disclosure(&tree, true)?.as_ref() != Some(button) {
                return Ok(None);
            }
            let Some(target) = action(&tree, name)? else {
                return Ok(None);
            };
            if !section(button).is_some_and(|group| group.contains(&target))
                || target.bool("AXEnabled") != Some(true)
                || !listed()
            {
                return Err(conflict("Codex project action changed"));
            }
            guard.press(&target)?;
            Ok(Some(()))
        },
        "Codex project action did not appear",
    )
    .await;
    // No second project press. Only fold the exact disclosure we opened,
    // and only while the input watcher and the empty window still agree.
    let tree = checked()?;
    if disclosure(&tree, true)?.as_ref() == Some(button) {
        guard.press(button)?;
    }
    codex_picker::until(
        || Ok((disclosure(&checked()?, false)?.as_ref() == Some(button)).then_some(())),
        "Codex Projects heading was not restored",
    )
    .await?;
    log::info!(
        "Native creation projects_restored=true action_pressed={}",
        result.is_ok()
    );
    result
}

pub(super) fn local_form(tree: &[Element]) -> bool {
    // On the compact form Location has no selected value. Require it
    // alongside the project inside the same composer utility bar. The
    // owner-scoped registry supplies the execution kind.
    let one = |test: fn(&Element) -> bool| single(tree.iter().filter(|n| test(n))).ok().flatten();
    let Some(location) = one(|n| n.role() == "AXPopUpButton" && label(n, "Location")) else {
        return false;
    };
    let Some(project) = one(|n| project_control(n).is_some()) else {
        return false;
    };
    one(|n| n.role() == "AXPopUpButton" && label(n, "Switch mode, current mode: Codex")).is_some()
        && location.bool("AXExpanded") == Some(false)
        && location
            .element("AXParent")
            .is_some_and(|bar| label(&bar, "Composer utility bar") && bar.contains(project))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_projects_heading_has_a_title_but_can_omit_the_description() {
        for description in [None, Some(""), Some("Projects")] {
            assert!(projects_heading(Some("Projects"), description));
        }
        assert!(!projects_heading(Some("Projects"), Some("Pinned")));
        assert!(!projects_heading(None, Some("Projects")));
        assert!(!projects_heading(Some("New chat in Projects"), None));
    }
}
