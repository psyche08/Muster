//! Locate the local Codex project action, including under a collapsed heading.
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
    use muster_agent::native_runtime::{ProjectRow, local_project_action};
    let expected = format!("Start new chat in {name}");
    let actions: Vec<_> = tree
        .iter()
        .filter(|n| {
            n.role() == "AXButton" && n.string("AXDescription").as_deref() == Some(&expected)
        })
        .collect();
    if actions.is_empty() {
        return Ok(None);
    }
    let ambiguous = || conflict("Ambiguous native control");
    let menu = format!("Project actions for {name}");
    let mut rows = Vec::with_capacity(actions.len());
    for button in &actions {
        // On the current project Codex wraps the create button in a
        // single-child group. Never walk through arbitrary ancestors.
        let parent = button.element("AXParent").ok_or_else(ambiguous)?;
        let (row, direct_child) = if parent.role() == "AXGroup"
            && parent.children().as_slice() == std::slice::from_ref(*button)
        {
            (parent.element("AXParent").ok_or_else(ambiguous)?, &parent)
        } else {
            (parent.clone(), *button)
        };
        let children = row.children();
        if row.role() != "AXButton"
            || !children.contains(direct_child)
            || !children.iter().any(|n| {
                n.role() == "AXPopUpButton" && n.string("AXDescription").as_deref() == Some(&menu)
            })
        {
            return Err(ambiguous());
        }
        rows.push(ProjectRow {
            title: row.string("AXTitle").ok_or_else(ambiguous)?,
            description: row.string("AXDescription").ok_or_else(ambiguous)?,
            // Chromium can omit the globe when a status icon is present.
            // Only direct text belongs to the host. The project label is nested.
            host_labels: children
                .iter()
                .filter(|n| n.role() == "AXStaticText")
                .map(|n| n.string("AXValue").ok_or_else(ambiguous))
                .collect::<Result<_, _>>()?,
            image_classes: children
                .iter()
                .filter(|n| n.role() == "AXImage")
                .filter_map(|n| {
                    n.attribute("AXDOMClassList")
                        .as_ref()
                        .and_then(ax::value_words)
                })
                .collect(),
        });
    }
    let index = local_project_action(name, &rows).ok_or_else(ambiguous)?;
    if actions[index].bool("AXEnabled") != Some(true) {
        return Err(conflict("Codex project action changed"));
    }
    if actions.len() > 1 {
        log::info!(
            "Native creation local project resolved among {} actions",
            actions.len()
        );
    }
    Ok(Some(actions[index].clone()))
}

pub(super) async fn reveal_and_press(
    guard: &Guard,
    root: &Element,
    window: &Element,
    button: &Element,
    cwd: &Path,
    name: &str,
) -> Result<(), Error> {
    let live = || {
        guard.check()?;
        let tree = nodes(window)?;
        if windows(root).as_slice() != std::slice::from_ref(window)
            || has_dialog(&tree)
            || window.bool("AXMinimized") == Some(true)
        {
            return Err(conflict("Codex project window changed"));
        }
        Ok(tree)
    };
    let checked = || {
        let tree = live()?;
        if !draft_free_window(guard.profile, window, &tree) {
            return Err(conflict("Codex project composer is not uniquely empty"));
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
        muster_agent::ax_recovery::project_creation(guard.profile.provider(), before.len()).await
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
    // The old editor disappears during navigation. Wait for the new page
    // without pressing anything, including the disclosure, during that gap.
    let tree = if result.is_ok() {
        log::info!("Native creation recovery project_pressed=true");
        codex_picker::until(
            || {
                let tree = live()?;
                if !home_ready(&tree, guard.profile, name)? {
                    return Ok(None);
                }
                if !draft_free_window(guard.profile, window, &tree) {
                    return Err(conflict("Codex new project composer is not empty"));
                }
                Ok(Some(tree))
            },
            "Codex project form did not settle",
        )
        .await?
    } else {
        checked()?
    };
    // No second project press. Only fold the exact disclosure we opened,
    // and only while the input watcher and the empty window still agree.
    if disclosure(&tree, true)?.as_ref() == Some(button) {
        guard.press(button)?;
    }
    codex_picker::until(
        || Ok((disclosure(&live()?, false)?.as_ref() == Some(button)).then_some(())),
        "Codex Projects heading was not restored",
    )
    .await?;
    log::info!(
        "Native creation projects_restored=true action_pressed={}",
        result.is_ok()
    );
    result
}

fn home_ready(tree: &[Element], profile: &App, name: &str) -> Result<bool, Error> {
    let Some(page) = single(tree.iter().filter(|n| new_page(profile.provider(), n)))? else {
        return Ok(false);
    };
    let form = nodes(page)?;
    let Some(editor) = single(form.iter().filter(|n| session_composer(profile, n)))? else {
        return Ok(false);
    };
    // The nested read can be newer than the window snapshot. Only use
    // an editor seen in both and with a readable value.
    ready_project(
        codex_home_heading(&form),
        form.iter().filter_map(project_control),
        tree.contains(editor) && editor.string("AXValue").is_some(),
        name,
    )
}

fn ready_project(
    home: bool,
    projects: impl Iterator<Item = CodexPicker>,
    editor: bool,
    name: &str,
) -> Result<bool, Error> {
    if !home || !editor {
        return Ok(false);
    }
    Ok(single(projects)? == Some(CodexPicker::Selected(name.to_owned())))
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

/// A missing execution preference cannot authorize the new form. Read
/// the live listbox in this window. Never press a row or change location.
pub(super) async fn verify_location(
    guard: &Guard,
    window: &Element,
    page: &Element,
) -> Result<(), Error> {
    let trigger = unique(page, |n| {
        n.role() == "AXPopUpButton" && label(n, "Location")
    })?
    .ok_or_else(|| conflict("Missing project location"))?;
    let live = || {
        guard.check()?;
        if !window.contains(page) || !page.contains(&trigger) || !label(&trigger, "Location") {
            return Err(conflict("Codex location control changed"));
        }
        nodes(window)
    };
    if !safe_to_navigate(guard.profile, window, &live()?)
        || trigger.bool("AXExpanded") != Some(false)
    {
        return Err(conflict("Codex location is not ready"));
    }
    guard.press(&trigger)?;
    let (dialog, list) = codex_picker::until(
        || {
            let tree = live()?;
            let Some(dialog) = single(tree.iter().filter(|n| is_dialog(n)))? else {
                return Ok(None);
            };
            if dialog.string("AXSubrole").as_deref() != Some("AXApplicationDialog")
                || trigger.bool("AXExpanded") != Some(true)
            {
                return Ok(None);
            }
            let search = unique(dialog, |n| {
                n.role() == "AXComboBox" && label(n, "Search locations")
            })?;
            let list = unique(dialog, |n| n.role() == "AXList" && label(n, "Suggestions"))?;
            Ok(search.and_then(|_| list.map(|list| (dialog.clone(), list))))
        },
        "Codex location dialog did not appear",
    )
    .await?;
    let selected = || {
        let rows = list.children();
        let mut marked = rows
            .iter()
            .filter(|row| row.bool("AXSelected") == Some(true));
        let row = marked.next()?;
        (marked.next().is_none()
            && row.role() == "AXStaticText"
            && row.bool("AXEnabled") == Some(true)
            && row.string("AXValue").as_deref() == Some("This computer")
            && rows
                .iter()
                .filter(|r| r.string("AXValue").as_deref() == Some("This computer"))
                .count()
                == 1)
            .then_some(row.clone())
    };
    let local = selected();
    let tree = live()?;
    if single(tree.iter().filter(|n| is_dialog(n)))? != Some(&dialog)
        || !dialog.contains(&list)
        || trigger.bool("AXExpanded") != Some(true)
    {
        return Err(conflict("Codex location dialog changed"));
    }
    let confirmed = local.is_some() && selected() == local;
    guard.press(&trigger)?;
    codex_picker::until(
        || {
            let tree = live()?;
            Ok((!has_dialog(&tree) && trigger.bool("AXExpanded") == Some(false)).then_some(()))
        },
        "Codex location dialog did not close",
    )
    .await?;
    if !confirmed {
        return Err(conflict("Codex did not select this computer"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoration_waits_for_the_selected_home_and_its_new_editor() {
        let check = |home, editor, projects: Vec<&str>| {
            ready_project(
                home,
                projects
                    .into_iter()
                    .map(|n| CodexPicker::Selected(n.to_owned())),
                editor,
                "Example",
            )
        };
        assert!(!check(false, true, vec!["Example"]).unwrap());
        assert!(!check(true, false, vec!["Example"]).unwrap());
        assert!(!check(true, true, vec!["Previous"]).unwrap());
        assert!(!check(true, true, vec![]).unwrap());
        assert!(check(true, true, vec!["Example", "Example"]).is_err());
        assert!(check(true, true, vec!["Example"]).unwrap());
    }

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
