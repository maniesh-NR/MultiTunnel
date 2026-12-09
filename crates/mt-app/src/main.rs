//! `mt-app` binary — the MultiTunnel GUI entry point.
//!
//! Usage:
//! * `mt-app`          — launch the windowed GUI against `MockService`
//!   (feature `mock`, default ON). The root crate launches the real backend
//!   by calling `mt_app::run_app` with its own `Arc<dyn MtService>`.
//! * `mt-app --fixture no-adapters` — launch without mock adapters or links.
//! * `mt-app --smoke`  — headless CI mode: build the app, drive the update
//!   loop and every screen's view for ~3 s (no display), exit 0.
//!
//! Limitation (documented): iced 0.13 requires a display for `run()`; the
//! `--smoke` path therefore never enters the iced runtime — it exercises
//! model + update + view construction only (see `mt_app::run_smoke`).

#[cfg(feature = "mock")]
fn main() -> Result<(), mt_app::Error> {
    use std::sync::Arc;
    use std::time::Duration;

    let mut flags = mt_app::Flags::from_args(std::env::args().skip(1));
    flags.mock_diagnostics =
        std::env::var_os("MT_MOCK_GUI_DIAGNOSTICS").as_deref() == Some(std::ffi::OsStr::new("1"));
    let service: Arc<dyn mt_service::MtService> = Arc::new(mock_service(flags.fixture));

    if flags.smoke {
        // Outside the iced runtime: drive the smoke loop on a dedicated
        // current-thread runtime (service init awaits are async).
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| mt_app::Error::NoBackend)?;
        let mut app = rt.block_on(mt_app::App::init_async(service, flags));
        let report = mt_app::run_smoke(&mut app, 6, Duration::from_millis(500))?;
        // Every screen view must have been built at least once.
        for scr in mt_app::Screen::ALL {
            let _ = scr; // exercised by the rotation inside run_smoke
        }
        tracing::info!(
            ticks = report.ticks,
            events = report.events_seen,
            views = report.views_built,
            "smoke run complete"
        );
        return Ok(());
    }

    tracing::info!("launching MultiTunnel GUI (mock backend)");
    mt_app::run_app(service, flags)
}

#[cfg(feature = "mock")]
fn mock_service(fixture: mt_app::Fixture) -> mt_app::MockService {
    match fixture {
        mt_app::Fixture::NoAdapters => mt_app::MockService::new_no_adapters(),
        mt_app::Fixture::Default => mt_app::MockService::new(),
    }
}

#[cfg(all(test, feature = "mock"))]
mod tests {
    use super::mock_service;
    use mt_app::{App, Flags, Screen};
    use mt_service::{MtService, ServiceState};
    use std::sync::Arc;

    #[test]
    fn fixture_cli_handles_invalid_and_conflicting_values() {
        use mt_app::Fixture;

        for args in [
            &["--fixture", "--smoke"][..],
            &["--fixture", "invalid", "--smoke"][..],
            &["--fixture", "no-adapters", "--fixture", "--smoke"][..],
            &[
                "--fixture",
                "no-adapters",
                "--fixture",
                "default",
                "--smoke",
            ][..],
        ] {
            let flags = Flags::from_args(args);
            assert!(flags.smoke);
            assert_eq!(flags.fixture, Fixture::Default);
            assert!(!flags.mock_diagnostics);
        }
        assert_eq!(
            Flags::from_args(["--smoke", "--fixture", "no-adapters"]).fixture,
            Fixture::NoAdapters
        );
    }

    #[tokio::test]
    async fn fixture_cli_selects_service_and_app_starts_on_status() {
        for (args, expected) in [
            (&[][..], (8, 3, 3, 3)),
            (&["--fixture", "default"][..], (8, 3, 3, 3)),
            (&["--fixture", "no-adapters"][..], (0, 0, 0, 0)),
        ] {
            let flags = Flags::from_args(args);
            let service = Arc::new(mock_service(flags.fixture));
            let adapters = service.adapters().await;
            let settings = service.settings().await;
            let status = service.status().await;
            assert_eq!(status.state, ServiceState::Disconnected);
            assert_eq!(
                (
                    adapters.len(),
                    adapters.iter().filter(|a| a.selected).count(),
                    settings.bonded_adapters.len(),
                    status.links.len()
                ),
                expected
            );
            let mut app = App::init_async(service.clone(), flags).await;
            assert_eq!(app.screen, Screen::Status);
            assert_eq!(app.adapters.is_empty(), expected.0 == 0);
            assert_eq!(app.status.as_ref().unwrap().links.len(), expected.3);
            drop(app.view());
            if expected.0 == 0 {
                service.connect().await;
                for _ in 0..4 {
                    let status = service.status().await;
                    assert_eq!(status.state, ServiceState::Disconnected);
                    drop(app.update(mt_app::Message::StatusLoaded(status)));
                    assert!(app.status.as_ref().unwrap().links.is_empty());
                    assert!(app.adapters.is_empty());
                }
                assert!(service.adapters().await.is_empty());
                assert!(service.settings().await.bonded_adapters.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn fixture_flags_do_not_replace_supplied_backend() {
        let flags = Flags::from_args(["--fixture", "no-adapters"]);
        let app = App::init_async(Arc::new(mt_app::MockService::new()), flags).await;
        assert_eq!(app.adapters.len(), 8);
        assert_eq!(app.status.unwrap().links.len(), 3);
    }
}

#[cfg(not(feature = "mock"))]
fn main() {
    eprintln!(
        "mt-app was built without a service backend; rebuild with feature `mock` \
         (default) or embed the real MtService from the root crate."
    );
    std::process::exit(1);
}
