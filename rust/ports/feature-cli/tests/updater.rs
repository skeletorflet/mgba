//! Behavior tests for the parts of the updater that have no C counterpart in `updater.c`:
//! version ordering (`ApplicationUpdater::UpdateInfo::operator<`), channel selection
//! (`ApplicationUpdater::currentChannel`) and the trait-driven check flow
//! (`AbstractUpdater`/`ApplicationUpdater::parseManifest`).
//!
//! The manifest reader itself is compared against the C oracle in `tests/differential.rs`.

use core_config::CoreConfig;
use feature_cli::updater::{
    Update, UpdateCheck, UpdateFetcher, UpdatePlatform, UpdaterContext, archive_path_in,
    channel_for, check_update, deregister, load, record, register,
};

fn update(rev: i32, version: Option<&str>) -> Update {
    Update {
        rev,
        version: version.map(str::to_owned),
        ..Update::default()
    }
}

#[test]
fn updates_order_by_revision_then_version() {
    let older = update(5, Some("9.9.9"));
    let newer = update(6, Some("0.0.1"));
    assert!(older.is_older_than(&newer));
    assert!(!newer.is_older_than(&older));
    assert!(!older.is_older_than(&older.clone()));

    // Either revision at zero falls back to the dotted versions.
    assert!(update(0, Some("0.9.0")).is_older_than(&update(0, Some("0.10.0"))));
    assert!(update(0, Some("0.10.0")).is_older_than(&update(0, Some("0.11.0"))));
    assert!(!update(0, Some("0.11.0")).is_older_than(&update(0, Some("0.10.0"))));
    assert!(!update(0, Some("1.2.3")).is_older_than(&update(0, Some("1.2.3"))));

    // A missing component compares as -1, as in the Qt implementation.
    assert!(update(0, Some("1.0")).is_older_than(&update(0, Some("1.0.0"))));
    assert!(!update(0, Some("1.0.0")).is_older_than(&update(0, Some("1.0"))));
    assert!(update(0, Some("1.0.0")).is_older_than(&update(0, Some("1.0.1"))));

    // Zero padding and leading plus signs parse as integers; unparseable components make the
    // comparison false in both directions.
    assert!(!update(0, Some("1.02.0")).is_older_than(&update(0, Some("1.2.0"))));
    assert!(update(0, Some("1.+2.0")).is_older_than(&update(0, Some("1.3.0"))));
    assert!(!update(0, Some("1.2.3-beta")).is_older_than(&update(0, Some("1.2.4"))));
    assert!(!update(0, Some("1.2.4")).is_older_than(&update(0, Some("1.2.3-beta"))));

    // A missing version string on either side is unordered.
    assert!(!update(0, None).is_older_than(&update(0, Some("1.0.0"))));
    assert!(!update(0, Some("1.0.0")).is_older_than(&update(0, None)));

    // One positive revision is not enough to use the revision; versions still decide.
    assert!(update(0, Some("1.0.0")).is_older_than(&update(3, Some("2.0.0"))));
    assert!(!update(0, Some("2.0.0")).is_older_than(&update(3, Some("1.0.0"))));
}

#[test]
fn channels_follow_the_branch_pattern() {
    for branch in [
        "0.11.0",
        "1.2.3",
        "refs/tags/1.2.3",
        "refs/heads/1.2.3",
        "tags/1.2.3",
        "heads/1.2.3",
        "123.456.789",
    ] {
        assert_eq!(channel_for(branch, "whatever"), "stable", "branch {branch}");
    }
    for branch in [
        "master",
        "v1.2.3",
        "1.2",
        "1.2.3.4",
        "refs/heads/feature",
        "1.2.x",
        "",
    ] {
        assert_eq!(channel_for(branch, "whatever"), "dev", "branch {branch}");
    }

    // The unknown branch falls back to the project version.
    assert_eq!(channel_for("(unknown)", "0.11.0"), "stable");
    assert_eq!(channel_for("(unknown)", "dev"), "dev");
    assert_eq!(channel_for("(unknown)", "0.11.0-c0ffee"), "dev");
}

const MANIFEST: &str = "\
[meta]
bucket=https://example.test/

[platform.win64]
stable.name=mGBA-0.11.0-win64.7z
stable.version=0.11.0
stable.rev=0
stable.size=42
stable.commit=deadbeef
dev.name=mGBA-0.11.0-win64-dev.7z
dev.version=0.11.0
dev.rev=5
";

#[derive(Clone)]
struct Platform {
    version: Update,
    channel: Option<&'static str>,
}

impl UpdatePlatform for Platform {
    fn platform(&self) -> &str {
        "win64"
    }

    fn manifest_location(&self) -> &str {
        "https://example.test/latest.ini"
    }

    fn current_version(&self) -> Update {
        self.version.clone()
    }

    fn current_channel(&self) -> String {
        match self.channel {
            Some(channel) => channel.to_owned(),
            // The trait default uses gitBranch/projectVersion; probe it with the real default
            // implementation by calling `channel_for` directly in the channel tests.
            None => channel_for("(unknown)", feature_cli::PROJECT_VERSION),
        }
    }
}

struct Fetcher {
    response: Option<&'static [u8]>,
    requested: Option<String>,
}

impl UpdateFetcher for Fetcher {
    fn fetch(&mut self, url: &str) -> Option<Vec<u8>> {
        self.requested = Some(url.to_owned());
        self.response.map(<[u8]>::to_vec)
    }
}

#[test]
fn check_flow_selects_the_current_channel() {
    let platform = Platform {
        version: update(0, Some("0.10.0")),
        channel: Some("stable"),
    };
    let mut fetcher = Fetcher {
        response: Some(MANIFEST.as_bytes()),
        requested: None,
    };
    let check = check_update(&platform, &mut fetcher).expect("manifest parsed");
    assert_eq!(
        fetcher.requested.as_deref(),
        Some("https://example.test/latest.ini")
    );
    assert_eq!(check.bucket.as_deref(), Some("https://example.test/"));
    assert_eq!(check.channel, "stable");
    assert_eq!(check.updates.len(), 2);
    assert_eq!(
        check.update_url().as_deref(),
        Some("https://example.test/mGBA-0.11.0-win64.7z")
    );
    assert!(check.is_newer(&platform));

    // Same version: not newer.
    let current = Platform {
        version: update(0, Some("0.11.0")),
        ..platform.clone()
    };
    assert!(!check.is_newer(&current));

    // Channel switch alone counts as available.
    let switched = Platform {
        version: update(0, Some("0.11.0")),
        channel: Some("dev"),
    };
    assert!(check.is_newer(&switched));

    // Recording writes each channel where `mUpdateRecord` expects it.
    let mut config = CoreConfig::new(None);
    check.record(&mut config);
    let recorded = load(&config, "update.stable").expect("stable recorded");
    assert_eq!(recorded.path.as_deref(), Some("mGBA-0.11.0-win64.7z"));
    assert_eq!(recorded.size, 42);
    assert_eq!(recorded.commit.as_deref(), Some("deadbeef"));
    let recorded = load(&config, "update.dev").expect("dev recorded");
    assert_eq!(recorded.rev, 5);

    // A channel missing from the manifest is not an available update.
    let dev_check = UpdateCheck {
        channel: "beta".to_owned(),
        ..check
    };
    assert!(dev_check.update().is_none());
    assert!(!dev_check.is_newer(&platform));
    assert!(dev_check.update_url().is_none());
}

#[test]
fn check_flow_reports_fetch_and_parse_failures() {
    let platform = Platform {
        version: update(0, Some("0.10.0")),
        channel: None,
    };
    let mut fetcher = Fetcher {
        response: None,
        requested: None,
    };
    assert!(check_update(&platform, &mut fetcher).is_none());

    let mut fetcher = Fetcher {
        response: Some(b"[platform.win64\nstable.name=x\n".as_slice()),
        requested: None,
    };
    assert!(check_update(&platform, &mut fetcher).is_none());

    let mut fetcher = Fetcher {
        response: Some(b"\xff\xfe".as_slice()),
        requested: None,
    };
    assert!(check_update(&platform, &mut fetcher).is_none());
}

#[test]
fn record_truncates_keys_at_the_c_buffer_size() {
    let prefix = "p".repeat(200);
    let mut config = CoreConfig::new(None);
    let value = Update {
        path: Some("first".to_owned()),
        sha256: Some("last".to_owned()),
        ..Update::default()
    };
    record(&mut config, &prefix, &value);
    let entries = config.configuration().enumerate(None);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0.len(), 127);
    assert_eq!(entries[0].1, "last");
}

#[test]
fn registration_populates_and_clears_the_update_section() {
    let mut config = CoreConfig::new(None);
    register(
        &mut config,
        "C:/Games/mGBA/mGBA.exe",
        "mGBA-0.11.0-win64.7z",
    );
    assert_eq!(
        feature_cli::updater::root(&config),
        Some(if cfg!(windows) {
            "C:\\Games\\mGBA"
        } else {
            "C:/Games/mGBA"
        })
    );
    assert_eq!(
        feature_cli::updater::command(&config),
        Some("C:/Games/mGBA/mGBA.exe")
    );
    assert_eq!(
        feature_cli::updater::archive_extension_of(&config),
        Some("7z")
    );
    assert_eq!(
        archive_path_in("C:/cache", &config).as_deref(),
        Some("C:/cache/update.7z")
    );

    deregister(&mut config);
    assert_eq!(feature_cli::updater::root(&config), None);
    assert_eq!(archive_path_in("C:/cache", &config), None);
}

#[test]
fn context_updates_are_keyed_by_channel() {
    let context = UpdaterContext::new(MANIFEST).expect("manifest");
    let mut platforms = context.platforms();
    platforms.sort();
    assert_eq!(platforms, vec!["win64".to_owned()]);
    assert_eq!(context.bucket(), Some("https://example.test/"));
    let updates = context.updates("win64");
    assert_eq!(updates["stable"].rev, 0);
    assert_eq!(updates["dev"].rev, 5);
    assert_eq!(
        context
            .update_for_channel("win64", "stable")
            .path
            .as_deref(),
        Some("mGBA-0.11.0-win64.7z")
    );
    assert!(
        context
            .update_for_channel("win64", "missing")
            .path
            .is_none()
    );
}
