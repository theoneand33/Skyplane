# Versions and release channels

Skyplane uses [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html). This page covers how version numbers are chosen and where they appear.

## Version numbers

| Change since the last stable release | Bump | Example |
| --- | --- | --- |
| Compatible fixes only | PATCH | 0.7.0 → 0.7.1 |
| A new capability, with or without fixes | MINOR, reset PATCH | 0.6.0 → 0.7.0 |
| An incompatible change to settings, data or supported systems | MAJOR, reset MINOR and PATCH | 0.9.2 → 1.0.0 |

While the major version is 0, the same rules apply. An urgent fix ships as a PATCH unless it also adds a capability.

A release candidate is a SemVer pre-release of the version it leads to: `0.7.0-rc.1`, `0.7.0-rc.2`, and so on. Precedence follows section 11 of the specification, so `0.6.0 < 0.7.0-rc.1 < 0.7.0-rc.2 < 0.7.0`, with numeric identifiers compared as numbers (`rc.10` follows `rc.9`). Build metadata (`+…`) is not used.

Each signed build gets a new `CFBundleVersion`, a positive integer that only increases across candidates and stable releases. If `0.7.0-rc.1` is build 7 and `0.7.0-rc.2` is build 8, the stable `0.7.0` is build 9 or later. `CFBundleShortVersionString` carries the SemVer string, and the Git tag is `v` followed by that string.

## Channels

| Channel | GitHub release | Who receives it |
| --- | --- | --- |
| Stable `vX.Y.Z` | Published, marked **Latest** | Everyone who opens the latest release |
| Release candidate `vX.Y.Z-rc.N` | Published as a **pre-release** only, or not published at all | Only people who download it by hand |

Skyplane does not look for updates. Copies of the Swift app (0.7.0 and earlier) do, in `zqkra/cloudglide`: they read only the release marked Latest there. **Never mark a release candidate as Latest, and never publish an `-rc` tag as a regular release.**

## Building a candidate

The version defaults to the one in [Cargo.toml](../linux/Cargo.toml), and the build number to the one in [build-app.sh](../scripts/build-app.sh). A candidate can be built from a clean checkout without editing the script:

```sh
SKYPLANE_DESKTOP_VERSION=0.7.0-rc.2 SKYPLANE_DESKTOP_BUILD_NUMBER=8 ./scripts/build-app.sh release
SKYPLANE_DESKTOP_NOTARY_PROFILE=<existing notary profile> ./scripts/build-dmg.sh 0.7.0-rc.2
./scripts/verify-release.sh 0.7.0-rc.2
```

Without a notary profile, `build-dmg.sh` produces a signed but un-notarized image, and `verify-release.sh` then fails at the stapled-ticket check. MAJOR, MINOR, PATCH and the build number are limited to nine digits so that every installed copy can read them.

`build-app.sh` records the build configuration in `Info.plist` as `SkyplaneBuildConfiguration`. `build-dmg.sh` and `verify-release.sh` refuse a debug build, so a rehearsal build cannot be packaged by mistake.

The release itself still bumps the committed values in the release pull request.
