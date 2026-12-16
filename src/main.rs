mod app;

fn main() -> anyhow::Result<()> {
    rex_rune::platform::init();
    let options = rex_rune::connection::Options::from_command_line();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    use rex_rune::update::installer::Recovery;
    // First of all, before settings move: undoing an interrupted update can hand this
    // launch back to the client that was installed before, which reads the old folders.
    let mut installed = true;
    let recovery_notice = match rex_rune::update::installer::recover_current_install() {
        Ok(Recovery::Restored(binary)) => {
            // No workspace actions have run yet; preserve all launch arguments.
            installed = false;
            Some(app::StartupNotice::Error(recovery_error(reexec(binary, &args))))
        }
        Ok(Recovery::Unchanged) => None,
        Ok(Recovery::Superseded) => Some(app::StartupNotice::Info(
            "A later installation superseded the interrupted update; its obsolete journal and backups were discarded.".into(),
        )),
        Err(error) => {
            installed = false;
            Some(app::StartupNotice::Error(recovery_error(error)))
        }
    };
    // The rename's one-time moves are for the client that is installed. After a rollback
    // that is the old one again, though this process still runs: a failed restart, a
    // recovery that stopped part-way, or another launch that undid the update while this
    // one waited (the file this program was started from is then gone).
    let installed = installed && std::env::current_exe().is_ok_and(|exe| exe.exists());
    if installed {
        // Before anything reads settings or update state: both moved with the rename.
        for (old, new) in rex_rune::legacy::migrate_user_dirs() {
            eprintln!("Moved {} to {}", old.display(), new.display());
        }
    }
    if options.check_update {
        let code = rex_rune::update::run_cli_check(&rex_rune::update::CheckConfig::default());
        std::process::exit(code);
    }
    // A 0.7.x updater installs this release under the old names. Give it the new ones.
    let moved = if installed {
        rex_rune::update::installer::migrate_legacy_install()
    } else {
        Ok(None)
    };
    let recovery_notice = match moved {
        Ok(_) => recovery_notice,
        Err(error) => {
            let notice = format!(
                "Could not finish moving this installation from rex-linux to rex-rune: {error:#}. Rex still works and tries again at the next start."
            );
            eprintln!("{notice}");
            // An update recovery notice, if there is one, is the more urgent of the two.
            recovery_notice.or(Some(app::StartupNotice::Error(notice)))
        }
    };
    // A `rex://session` link goes to a window already open, if one takes it; a recovery or
    // migration notice still opens a window of its own to say so.
    if recovery_notice.is_none() && app::forward_link(&options) {
        return Ok(());
    }
    // A quit ends the process inside app::run, where Restart to finish starts the installed
    // client with this launch's overrides (`app::exit`).
    app::run(
        options,
        recovery_notice,
        |_| {},
        app::exit::restart_with(args),
    )
}

fn recovery_error(error: impl std::fmt::Display) -> String {
    let notice = format!(
        "Update recovery failed: {error:#}. Rex will still open. See docs/self-updates.md for manual recovery."
    );
    eprintln!("{notice}");
    notice
}

fn reexec(binary: std::path::PathBuf, args: &[std::ffi::OsString]) -> anyhow::Error {
    app::platform::restart(binary, args)
}
