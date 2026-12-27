//! Finding, trusting and remembering CLIs.
mod common;
use common::{Home, discover, real, starts};
use mms_domain::ProviderId::{ClaudeCode, Codex, OpenCode};
use mms_providers::{Call, Catalog, Executable, Kind, Operation, Problem, Status, Unusable, run};
use std::{
    env, fs,
    time::{Duration, Instant},
};

const NPM_SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";

#[cfg(unix)]
fn make_runnable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
#[cfg(windows)]
fn make_runnable(_: &std::path::Path) {}

/// A handle from before a file was replaced must not start the new file.
fn assert_not_run(stale: &Executable) {
    let call = Call {
        operation: Operation::Version,
        args: &["--version".into()],
        input: b"",
        timeout: Duration::from_secs(10),
        max_output: 1000,
    };
    assert!(!run(stale, &call, &|| false).0.unwrap_err().started);
}

#[test]
fn finds_each_cli_without_a_path_and_reads_its_version_once() {
    let home = Home::new();
    let codex = home.install(".local/bin/codex");
    let claude = home.install(".local/bin/claude");
    let opencode = home.install(".opencode/bin/opencode");
    let catalog = home.catalog();
    for _ in 0..2 {
        let found = discover(&catalog, &|| false);
        let seen: Vec<_> = found
            .iter()
            .map(|f| (f.provider, f.resolved.clone(), f.status, f.kind))
            .collect();
        let ready = |provider, path| (provider, path, Status::Ready, Some(Kind::Native));
        assert_eq!(
            seen,
            [
                ready(Codex, codex.clone()),
                ready(ClaudeCode, claude.clone()),
                ready(OpenCode, opencode.clone())
            ]
        );
        assert!(found.iter().all(|f| f.version.as_deref() == Some("1.2.3")));
    }
    assert_eq!(starts(&codex), 1);
    assert_eq!(catalog.executable(Codex).unwrap().version(), Some("1.2.3"));
}

#[test]
fn path_duplicates_appear_once_and_path_order_wins() {
    let home = Home::new();
    home.install(".local/bin/codex");
    let first = home.install(".bun/bin/codex");
    let mut search = home.search();
    let bun = home.path.join(".bun/bin");
    search.path = Some(env::join_paths([&bun, &bun.join("../bin")]).unwrap());
    let catalog = Catalog::new(search);
    let found = catalog.scan(Codex);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].resolved, first);
    assert_eq!(catalog.executable(Codex).unwrap().resolved(), first);
}

#[cfg(unix)]
#[test]
fn links_are_resolved_deduplicated_and_ignored_when_stale() {
    use std::os::unix::fs::symlink;
    let home = Home::new();
    let target = home.install(".local/share/claude/versions/2.0.0");
    let bin = home.path.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    symlink(&target, bin.join("claude")).unwrap();
    fs::create_dir_all(home.path.join(".claude/local")).unwrap();
    symlink(&target, home.path.join(".claude/local/claude")).unwrap();
    symlink(home.path.join("gone"), bin.join("codex")).unwrap();
    let catalog = home.catalog();
    let found = catalog.scan(ClaudeCode);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, bin.join("claude"));
    assert_eq!(found[0].resolved, target);
    assert!(catalog.scan(Codex).is_empty());
    assert_eq!(catalog.executable(Codex).unwrap_err(), Unusable::Missing);
}

#[cfg(unix)]
#[test]
fn a_node_script_runs_with_the_node_beside_it() {
    let home = Home::new();
    let version = home.path.join(".nvm/versions/node/v24.1.0");
    let script = version.join("lib/node_modules/@openai/codex/bin/codex.js");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(&script, "#!/usr/bin/env node\n").unwrap();
    make_runnable(&script);
    fs::create_dir_all(version.join("bin")).unwrap();
    std::os::unix::fs::symlink(&script, version.join("bin/codex")).unwrap();
    let catalog = home.catalog();
    assert_eq!(
        catalog.scan(Codex)[0].status,
        Status::Broken(Problem::NodeMissing)
    );
    common::install(&version.join("bin/node"));
    let found = &discover(&catalog, &|| false)[0];
    assert_eq!(found.kind, Some(Kind::Node));
    assert_eq!(found.resolved, script);
    assert_eq!(found.version.as_deref(), Some("1.2.3"));
}

/// A shim of mise links to mise itself, which would answer as the CLI.
#[cfg(unix)]
#[test]
fn a_shim_that_needs_its_name_is_passed_over_for_the_real_cli() {
    use std::os::unix::fs::symlink;
    let home = Home::new();
    let mise = home.install(".local/bin/mise");
    let shim = home.path.join(".local/share/mise/shims/opencode");
    fs::create_dir_all(shim.parent().unwrap()).unwrap();
    symlink(&mise, &shim).unwrap();
    let catalog = home.catalog();
    let broken = Unusable::Broken(Problem::UnknownWrapper);
    assert_eq!(catalog.executable(OpenCode).unwrap_err(), broken);
    assert_eq!(catalog.locate(OpenCode, &shim).unwrap_err(), broken);

    // A newer Node without the CLI, and a link to the version that has it.
    let node = home.path.join(".local/share/mise/installs/node");
    let real = home.install(".local/share/mise/installs/node/22.21.1/bin/opencode");
    fs::create_dir_all(node.join("24.22.0/bin")).unwrap();
    symlink(node.join("22.21.1"), node.join("22")).unwrap();
    // Versions are listed once, when the app starts.
    let catalog = home.catalog();
    let ready: Vec<_> = discover(&catalog, &|| false)
        .into_iter()
        .filter(|found| found.status == Status::Ready)
        .collect();
    assert_eq!(ready.len(), 1);
    assert!(ready[0].in_use && ready[0].resolved == real);
    assert_eq!(starts(&real), 1);
    assert_eq!(starts(&mise), 0);
}

/// Runs everywhere, because the wrapper is read as text and never executed.
#[test]
fn a_windows_wrapper_runs_its_script_and_an_altered_one_is_refused() {
    let home = Home::new();
    let bin = home.path.join(".local/bin");
    let node = home.install(".local/bin/node");
    let script = bin.join("node_modules/@openai/codex/bin/codex.js");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(&script, "").unwrap();
    let shim = bin.join("codex.cmd");
    fs::write(&shim, NPM_SHIM).unwrap();
    make_runnable(&shim);
    let catalog = home.catalog();
    let mut executable = catalog.choose(Codex, &shim, None).unwrap();
    assert_eq!(executable.resolved(), script);
    catalog.version(&mut executable, &|| false).unwrap();
    assert_eq!(executable.version(), Some("1.2.3"));
    if cfg!(windows) {
        assert_eq!(catalog.scan(Codex)[0].resolved, script);
    }

    let before = starts(&node);
    fs::write(&shim, NPM_SHIM.replace("%*", "%* & calc")).unwrap();
    assert_eq!(
        catalog.executable(Codex).unwrap_err(),
        Unusable::Broken(Problem::UnknownWrapper)
    );
    assert_not_run(&executable);
    assert_eq!(starts(&node), before);
}

#[test]
fn a_project_cannot_replace_the_configured_cli() {
    let home = Home::new();
    let configured = home.install(".local/bin/codex");
    let project = home.path.join("work/project");
    let planted = home.install("work/project/codex");
    let nested = home.install("work/project/node_modules/.bin/codex");
    fs::write(project.join("package.json"), "{}").unwrap();
    let elsewhere = home.install("empty/codex");

    let mut search = home.search();
    search.current_dir = Some(home.path.join("empty"));
    let entries = [
        "".into(),
        ".".into(),
        project.clone(),
        nested.parent().unwrap().into(),
        home.path.join("empty"),
    ];
    search.path = Some(env::join_paths(entries).unwrap());
    let catalog = Catalog::new(search);

    let found = discover(&catalog, &|| false);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].resolved, configured);
    assert_eq!(catalog.executable(Codex).unwrap().resolved(), configured);
    // Not even an explicit, confirmed choice may point there.
    for path in [&planted, &nested, &elsewhere] {
        assert_eq!(
            catalog.choose(Codex, path, Some(path)).unwrap_err(),
            Unusable::UnsafeLocation
        );
        assert_eq!(starts(path), 0);
    }
    let relative = std::path::Path::new("codex");
    assert_eq!(
        catalog.choose(Codex, relative, Some(relative)).unwrap_err(),
        Unusable::UnsafeLocation
    );
    assert_eq!(catalog.executable(Codex).unwrap().resolved(), configured);
}

#[test]
fn an_unfamiliar_cli_never_runs_before_its_resolved_path_is_confirmed() {
    let home = Home::new();
    let cli = home.install("tools/codex");
    let mut search = home.search();
    search.path = Some(home.path.join("tools").into());
    let catalog = Catalog::new(search);
    let found = discover(&catalog, &|| false);
    assert_eq!(found[0].status, Status::NeedsConfirmation);
    assert_eq!(found[0].resolved, cli);
    for refused in [
        catalog.executable(Codex),
        catalog.choose(Codex, &cli, None),
        catalog.choose(Codex, &cli, Some(&home.path)),
    ] {
        assert_eq!(refused.unwrap_err(), Unusable::NeedsConfirmation);
    }
    assert_eq!(starts(&cli), 0);
    catalog.choose(Codex, &cli, Some(&cli)).unwrap();
    let mut chosen = catalog.executable(Codex).unwrap();
    catalog.version(&mut chosen, &|| false).unwrap();
    assert_eq!(starts(&cli), 1);
}

#[cfg(unix)]
#[test]
fn a_cli_that_anyone_can_replace_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    let cli = home.install(".local/bin/codex");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o777)).unwrap();
    let catalog = home.catalog();
    assert!(catalog.scan(Codex).is_empty());
    assert_eq!(
        catalog.choose(Codex, &cli, Some(&cli)).unwrap_err(),
        Unusable::UnsafeLocation
    );
}

#[test]
fn replacing_or_removing_a_cli_invalidates_what_is_cached() {
    let home = Home::new();
    let cli = home.install(".local/bin/codex");
    let other = home.install(".bun/bin/codex");
    let catalog = home.catalog();
    catalog.choose(Codex, &cli, None).unwrap();
    discover(&catalog, &|| false);
    let old = catalog.executable(Codex).unwrap();
    assert_eq!(old.version(), Some("1.2.3"));

    fs::remove_file(&cli).unwrap();
    // The user chose this one, so the other installation must not step in.
    assert_eq!(
        catalog.executable(Codex).unwrap_err(),
        Unusable::ChoiceMissing
    );
    home.install(".local/bin/codex");
    fs::write(cli.with_extension("mode"), "codex-cli 2.0.0-beta.1 (x)\n").unwrap();
    let mut new = catalog.executable(Codex).unwrap();
    assert_eq!(new.version(), None);
    let before = starts(&cli);
    assert_not_run(&old);
    assert_eq!(starts(&cli), before, "a replaced file must not run");
    catalog.version(&mut new, &|| false).unwrap();
    assert_eq!(new.version(), Some("2.0.0-beta.1"));

    // An automatic choice moves on to the installation that is left.
    let automatic = home.catalog();
    assert_eq!(real(automatic.executable(Codex).unwrap().resolved()), cli);
    fs::remove_file(&cli).unwrap();
    assert_eq!(automatic.executable(Codex).unwrap().resolved(), other);
}

#[test]
fn odd_or_hung_version_answers_leave_the_version_unknown() {
    let home = Home::new();
    let codex = home.install(".local/bin/codex");
    fs::write(codex.with_extension("mode"), "token=sk-secret 1.2\n").unwrap();
    let opencode = home.install(".local/bin/opencode");
    fs::write(opencode.with_extension("mode"), "hang").unwrap();
    let claude = home.install(".local/bin/claude");
    let began = Instant::now();
    let done = || starts(&opencode) > 0 && began.elapsed() > Duration::from_secs(2);
    let found = discover(&home.catalog(), &done);
    assert!(began.elapsed() < Duration::from_secs(8));
    let versions: Vec<_> = found.iter().map(|f| f.version.as_deref()).collect();
    assert_eq!(versions, [None, Some("1.2.3"), None]);
    assert_eq!(starts(&claude), 1);
    assert!(!format!("{found:?}").contains("sk-secret"));
}

#[test]
fn a_choice_by_id_is_exactly_the_file_shown_and_survives_a_restart() {
    let home = Home::new();
    let usual = home.install(".local/bin/codex");
    let own = home.install("tools/codex");
    let catalog = home.catalog();
    let in_use = |catalog: &Catalog| {
        let found = catalog.discover(Codex, &|| false);
        let used = found.into_iter().find(|f| f.in_use).unwrap();
        (used.resolved, used.status, used.version)
    };
    let ready = |file: &std::path::PathBuf| (file.clone(), Status::Ready, Some("1.2.3".into()));
    assert_eq!(in_use(&catalog), ready(&usual));

    // The user points to a file. It is offered, and does not run yet.
    let relative = std::path::Path::new("codex");
    assert_eq!(
        catalog.locate(Codex, relative),
        Err(Unusable::UnsafeLocation)
    );
    let gone = home.path.join("gone");
    assert_eq!(catalog.locate(Codex, &gone), Err(Unusable::Missing));
    catalog.locate(Codex, &own).unwrap();
    let offered = catalog.discover(Codex, &|| false).pop().unwrap();
    assert_eq!(offered.status, Status::NeedsConfirmation);
    assert_eq!((offered.resolved, offered.in_use), (own.clone(), false));
    assert_eq!(starts(&own), 0);

    let unknown = uuid::Uuid::from_u128(1);
    assert_eq!(catalog.select(Codex, unknown), Err(Unusable::Missing));
    assert_eq!(in_use(&catalog), ready(&usual));
    let selected = catalog.select(Codex, offered.id).unwrap();
    assert_eq!(selected.confirmed.as_ref(), Some(&own));
    assert_eq!(in_use(&catalog), ready(&own));
    // Choosing it again changes nothing.
    assert_eq!(catalog.select(Codex, offered.id).unwrap(), selected);

    let next = home.catalog();
    next.restore(Codex, selected);
    assert_eq!(in_use(&next), ready(&own));
    fs::remove_file(&own).unwrap();
    assert_eq!(next.executable(Codex).unwrap_err(), Unusable::ChoiceMissing);
    let left = next.scan(Codex);
    assert_eq!(left.len(), 1);
    let back = next.select(Codex, left[0].id).unwrap();
    assert_eq!((back.path, back.confirmed), (usual.clone(), None));
    assert_eq!(in_use(&next), ready(&usual));
}
