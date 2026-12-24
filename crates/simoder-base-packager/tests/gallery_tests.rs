#![forbid(unsafe_code)]

//! Luau 0.654 VM integration test for `mods/simoder.ui_gallery` + `Simoder-Base` `scripts/gallery/*`:
//! verifies lazy registration of all Vanilla + Custom component pages via `ModInterfaces` (the
//! expected page count and per-origin split are derived from the Base gallery catalog itself),
//! Launcher-styled `LauncherShell`/`AppBar`/`WindowControls`, `Custom.TreeTable` drawer,
//! `Custom.Accordion` docs, `Custom.ComboBox`/`Custom.Slider` playground, Side-by-Side comparison,
//! and `UiManager` node validation.

use std::fs;
use std::path::{Path, PathBuf};

use simoder_base_packager::run_base_luau_test_module;
use tempfile::TempDir;

fn base_repo_root() -> PathBuf {
    if let Ok(dir) = std::env::var("SIMODER_BASE_DIR") {
        return PathBuf::from(dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("ecosystem root")
        .join("Simoder-Base")
}

fn devtools_repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("Simoder-DevTools root")
        .to_path_buf()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy file");
        }
    }
}

fn gallery_repo_root() -> PathBuf {
    if let Ok(dir) = std::env::var("SIMODER_UI_GALLERY_DIR") {
        return PathBuf::from(dir);
    }
    let sibling = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("ecosystem root")
        .join("Simoder-UI-Gallery");
    if sibling.join("scripts").is_dir() {
        return sibling;
    }
    devtools_repo_root().join("mods").join("simoder.ui_gallery")
}

#[test]
fn ui_gallery_all_base_pages_render_and_pass_ui_manager_validation_in_luau_vm() {
    let base_root = base_repo_root();
    let gallery_scripts = gallery_repo_root().join("scripts");

    let temp = TempDir::new().expect("tempdir");
    let root = temp.path();
    fs::create_dir_all(root.join("scripts/services")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    copy_dir_recursive(&base_root.join("scripts/lib"), &root.join("scripts/lib"));
    copy_dir_recursive(
        &base_root.join("scripts/gallery"),
        &root.join("scripts/gallery"),
    );
    fs::copy(
        base_root.join("scripts/services/ui-manager.luau"),
        root.join("scripts/services/ui-manager.luau"),
    )
    .unwrap();
    fs::copy(
        base_root.join("scripts/services/mod-interfaces.luau"),
        root.join("scripts/services/mod-interfaces.luau"),
    )
    .unwrap();
    copy_dir_recursive(&gallery_scripts, &root.join("gallery"));

    let harness = r#"
local UiKit = require("../scripts/lib/ui-kit")
local UiManager = require("../scripts/services/ui-manager")
local ModInterfaces = require("../scripts/services/mod-interfaces")
local BaseGalleryCatalog = require("../scripts/gallery/init")
local Gallery = require("../gallery/init")

local function walkAssertNoErrors(node)
    if type(node) ~= "table" then return end
    local txt = tostring(node.text or "")
    assert(string.find(txt, "Playground render error:", 1, true) == nil, "Found playground error: " .. txt)
    assert(string.find(txt, "Vanilla render error:", 1, true) == nil, "Found vanilla error: " .. txt)
    assert(string.find(txt, "Example render error:", 1, true) == nil, "Found example error: " .. txt)
    for _, key in ipairs({ "children", "rows", "items", "toolbar", "tabs" }) do
        if type(node[key]) == "table" then
            for _, ch in ipairs(node[key]) do
                walkAssertNoErrors(ch)
            end
        end
    end
    if type(node.appBar) == "table" then walkAssertNoErrors(node.appBar) end
    if type(node.windowControls) == "table" then walkAssertNoErrors(node.windowControls) end
end

local function collectNavEntryIds(node, out)
    if type(node) ~= "table" then return end
    if type(node.id) == "string" and string.sub(node.id, 1, 4) == "nav_" then
        table.insert(out, node.id)
    end
    for _, key in ipairs({ "children", "rows", "items", "toolbar", "tabs" }) do
        if type(node[key]) == "table" then
            for _, ch in ipairs(node[key]) do
                collectNavEntryIds(ch, out)
            end
        end
    end
end

local function collectNodeIdsByPrefix(node, out, prefix)
    if type(node) ~= "table" then return end
    if type(node.id) == "string" and string.sub(node.id, 1, #prefix) == prefix then
        table.insert(out, node.id)
    end
    for _, key in ipairs({ "children", "rows", "items", "toolbar", "tabs" }) do
        if type(node[key]) == "table" then
            for _, ch in ipairs(node[key]) do
                collectNodeIdsByPrefix(ch, out, prefix)
            end
        end
    end
    if type(node.appBar) == "table" then collectNodeIdsByPrefix(node.appBar, out, prefix) end
    if type(node.windowControls) == "table" then collectNodeIdsByPrefix(node.windowControls, out, prefix) end
end

local function findKind(node, kind)
    if type(node) ~= "table" then return nil end
    if node.kind == kind then return node end
    for _, key in ipairs({ "children", "rows", "items", "toolbar", "tabs" }) do
        if type(node[key]) == "table" then
            for _, ch in ipairs(node[key]) do
                local hit = findKind(ch, kind)
                if hit then return hit end
            end
        end
    end
    if type(node.appBar) == "table" then
        local hit = findKind(node.appBar, kind)
        if hit then return hit end
    end
    if type(node.windowControls) == "table" then
        local hit = findKind(node.windowControls, kind)
        if hit then return hit end
    end
    return nil
end

return {
    onEnable = function()
        local uiHost = {
            syncPatches = function(_patches) return true end,
            drainEvents = function() return {} end,
        }
        local uiMgr = UiManager.create(uiHost)
        local ifaceBroker = ModInterfaces.create({
            isModInstalled = function(id) return id == "simoder.base" or id == "simoder.ui_gallery" end,
            isModEnabled = function(id) return id == "simoder.base" or id == "simoder.ui_gallery" end,
        })

        local lastWinSpec = nil
        local lastWinHandler = nil

        local function makeModApi(modId, modName)
            return {
                ui = {
                    kit = UiKit,
                    register = function(spec)
                        uiMgr.registerPatch({
                            patchId = modId .. "." .. tostring(spec.id),
                            ownerModId = modId,
                            ownerGeneration = 1,
                            view = spec.view or "*",
                            slot = spec.slot or "hud.top",
                            op = "append",
                            node = spec.node,
                        })
                    end,
                    remove = function(id)
                        uiMgr.removePatch(modId, modId .. "." .. tostring(id))
                    end,
                },
                i18n = {
                    t = function(k) return "[" .. tostring(k) .. "]" end,
                },
                windows = {
                    open = function(spec, onEvent)
                        lastWinSpec = spec
                        lastWinHandler = onEvent
                        walkAssertNoErrors(spec.node)
                        uiMgr.registerPatch({
                            patchId = "gallery.app_window",
                            ownerModId = modId,
                            ownerGeneration = 1,
                            view = "app.window",
                            slot = "window.root",
                            op = "append",
                            node = spec.node,
                        })
                    end,
                    close = function(_id) end,
                },
                interfaces = ifaceBroker.forMod(modId, modName, 1),
                devTools = { register = function(_desc, _cb) end },
                keybinds = { register = function(_desc, _cb) end },
            }
        end

        Gallery.onEnable(makeModApi("simoder.ui_gallery", "Simoder UI Gallery"))
        local galleryApi = ifaceBroker.forMod("test.probe", "Test Probe", 1).get("simoder.ui_gallery")
        assert(galleryApi ~= nil, "Gallery must export interface")
        assert(galleryApi.count() == 0, "Gallery standalone must start with 0 hardcoded pages, got " .. tostring(galleryApi.count()))

        -- Derive the expected page count from the Base catalog fixture instead of hardcoding it.
        local expected = { total = 0, vanilla = 0, custom = 0 }
        local probe = {
            register = function(spec)
                expected.total += 1
                if spec.origin == "vanilla" then
                    expected.vanilla += 1
                else
                    expected.custom += 1
                end
            end,
        }
        local probeRegistered = BaseGalleryCatalog.registerAll(probe)
        assert(probeRegistered == expected.total, "Fixture probe must see every Base catalog page")
        assert(expected.total > 0, "Base gallery catalog must register at least one page")

        local baseInterfaces = ifaceBroker.forMod("simoder.base", "Simoder Base", 1)
        assert(baseInterfaces.isInstalled("simoder.ui_gallery") == true)
        assert(baseInterfaces.isEnabled("simoder.ui_gallery") == true)
        local baseRegistered = BaseGalleryCatalog.registerAll(baseInterfaces)
        assert(baseRegistered == expected.total, "Base catalog registerAll must report the fixture count")

        assert(galleryApi.count() == expected.total, string.format(
            "Expected %d Base pages (%d Vanilla + %d Custom), got %d",
            expected.total, expected.vanilla, expected.custom, galleryApi.count()))

        galleryApi.open()
        assert(lastWinSpec ~= nil and type(lastWinHandler) == "function", "Window must open")
        assert(lastWinSpec.node.kind == "launcher_shell", "Root must be launcher_shell")
        assert(findKind(lastWinSpec.node, "custom_app_bar") ~= nil, "Must include pinned custom_app_bar")
        assert(findKind(lastWinSpec.node, "custom_window_controls") ~= nil, "Must include custom_window_controls")
        assert(findKind(lastWinSpec.node, "tree_table") ~= nil, "Must include Custom.TreeTable drawer")
        assert(findKind(lastWinSpec.node, "custom_tabs") ~= nil, "Must use Custom.Tabs for non-stretched page tabs")

        local navIds = {}
        collectNavEntryIds(lastWinSpec.node, navIds)
        assert(#navIds == expected.total, string.format(
            "All %d Base components must appear in expanded TreeTable drawer, got %d",
            expected.total, #navIds))

        for _, navId in ipairs(navIds) do
            lastWinHandler({ action = "gallery_select_entry", targetId = navId })
            lastWinHandler({ action = "gallery_page_tab", value = "docs" })
            local acc = findKind(lastWinSpec.node, "accordion")
            assert(acc ~= nil, "Docs tab must render Custom.Accordion")
            lastWinHandler({ action = "gallery_toggle_doc_section", targetId = "doc_props", value = "false" })
            local accCollapsed = findKind(lastWinSpec.node, "accordion")
            assert(accCollapsed.items[2].expanded == false, "Accordion section collapse must persist across re-render")
            lastWinHandler({ action = "gallery_toggle_doc_section", targetId = "doc_props", value = "true" })
            lastWinHandler({ action = "gallery_page_tab", value = "examples" })
            lastWinHandler({ action = "gallery_code_lang", value = "tsx" })
            lastWinHandler({ action = "gallery_code_lang", value = "jsx" })
            lastWinHandler({ action = "gallery_code_lang", value = "luau" })
            lastWinHandler({ action = "gallery_page_tab", value = "playground" })
        end

        -- Verify Side-by-Side Vanilla vs Custom comparison + 1:1 Reset Size on Custom Button
        lastWinHandler({ action = "gallery_select_entry", targetId = "nav_simoder.base.custom_button" })
        lastWinHandler({ action = "gallery_toggle_compare" })
        assert(string.find(tostring(lastWinSpec.node.children[2].kind or ""), "split_view") ~= nil)
        lastWinHandler({ action = "gallery_reset_size" })
        lastWinHandler({ action = "gallery_toggle_compare" })

        -- Verify native maximize/restore state synchronization
        lastWinHandler({ action = "window_maximized_changed", value = "true" })
        local winControls = findKind(lastWinSpec.node, "custom_window_controls")
        assert(winControls ~= nil and winControls.maximized == true, "WindowControls must reflect maximized=true")
        lastWinHandler({ action = "window_maximized_changed", value = "false" })

        -- Verify Origin labels: SIMODER for custom, VANILLA for vanilla, custom mod origin verbatim, and modName fallback
        local TreeModel = require("../gallery/tree_model")
        local function tProbe(k)
            if k == "originCustom" then return "SIMODER"
            elseif k == "originVanilla" then return "VANILLA"
            elseif k == "originMod" then return "MOD" end
            return k
        end
        assert(TreeModel.resolveOriginLabel(tProbe, { origin = "SIMODER", ownerModId = "simoder.base" }) == "SIMODER")
        assert(TreeModel.resolveOriginLabel(tProbe, { origin = "VANILLA", ownerModId = "simoder.base" }) == "VANILLA")
        galleryApi.register({
            id = "hydro_card",
            origin = "HydroMod",
            title = "Hydro Card",
            render = function(_s, k) return k.Text("Hydro") end,
        }, { modId = "alpha.hydro", modName = "Hydro Systems" })
        galleryApi.register({
            id = "auto_origin_card",
            title = "Auto Origin Card",
            render = function(_s, k) return k.Text("Auto") end,
        }, { modId = "beta.traffic", modName = "TrafficPlus" })
        assert(TreeModel.resolveOriginLabel(tProbe, { origin = "HydroMod", ownerModId = "alpha.hydro", ownerModName = "Hydro Systems" }) == "HydroMod")
        assert(TreeModel.resolveOriginLabel(tProbe, { origin = "TrafficPlus", ownerModId = "beta.traffic", ownerModName = "TrafficPlus" }) == "TrafficPlus")

        -- Removed legacy usage fields must not synthesize an example row.
        galleryApi.register({
            id = "legacy_usage_only",
            title = "Legacy Usage Only",
            usageLuau = 'kit.Text("legacy")',
            usageTsx = "export function Legacy() { return null; }",
            playground = { render = function(_s, k) return k.Text("Legacy") end },
        }, { modId = "legacy.mod", modName = "Legacy Mod" })
        local legacyExampleIds = {}
        collectNodeIdsByPrefix(lastWinSpec.node, legacyExampleIds, "navex_legacy.mod.legacy_usage_only")
        assert(#legacyExampleIds == 0, "usageLuau/usageTsx must not synthesize example rows: " .. table.concat(legacyExampleIds, ", "))

        -- Verify Inspector pending approval banner & search filtering
        lastWinHandler({ action = "gallery_inspector_panel", value = "pending_approval" })
        lastWinHandler({ action = "gallery_search", value = "combobox" })
        lastWinHandler({ action = "gallery_search", value = "" })
        lastWinHandler({ action = "gallery_copy_code" })
        lastWinHandler({ action = "gallery_dismiss_banner" })

        uiMgr.stop()
    end,
}
"#;
    fs::write(root.join("tests/gallery_smoke.luau"), harness).unwrap();

    run_base_luau_test_module(root, "tests/gallery_smoke.luau").expect(
        "simoder.ui_gallery + Simoder-Base base-page smoke test must pass in Luau 0.654 VM",
    );
}

#[test]
fn ui_gallery_owned_luau_tests_pass_in_luau_vm() {
    let gallery_root = gallery_repo_root();
    for entry in [
        "tests/tree_model_tests.luau",
        "tests/registration_tests.luau",
    ] {
        run_base_luau_test_module(&gallery_root, entry).unwrap_or_else(|error| {
            panic!("Simoder-UI-Gallery {entry} must pass in Luau 0.654 VM: {error}")
        });
    }
}
