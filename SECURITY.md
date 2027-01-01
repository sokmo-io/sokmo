# Security policy

Sokmo runs as root on your servers through its agent, so we treat security reports as the most
important issues we get.

## Reporting a vulnerability

Please report it privately, not in a public issue or pull request:

- Use GitHub's private reporting: **Security → Report a vulnerability** on
  [sokmo-io/sokmo](https://github.com/sokmo-io/sokmo/security/advisories/new).

Include what you found, how to reproduce it, and the version (panel commit and `sokmo-agent version`).
Never send a copy of a database or raw logs: the few lines that matter are enough, without personal data or keys.
We reply within a few days, keep you updated while we fix it, and credit you in the advisory unless you
ask us not to.

## Before you look for weak points

[Who trusts whom](docs/trust.md) shows the parts, what each may do and what belongs to a review. The
[commands of the agent](docs/agent-commands.md) are everything that the panel can ask of root.

Nobody outside the project has reviewed Sokmo yet. We check every change ourselves, but that is not
the same as an independent review.

## Supported versions

Sokmo is in early development. Fixes go into the latest panel release and the latest `sokmo-agent`
package on apt.sokmo.io; please update to them. [Which versions get fixes](docs/supported-versions.md).

## Signing in to the panel

If a browser with access to your panel is lost or stolen, open **Settings → Security** on another
one, choose **Sign out everywhere**, then change your password. Changing the password alone also
ends every other session and forgets every remembered device. Access tokens and connected apps are
separate: revoke those under **Connections → AI clients**.

[How sessions, remembered devices and confirmations work](docs/architecture.md#sign-in-and-sessions).

## Panel release signatures

The installer embeds the [Sokmo Release Signing Key](ops/sokmo-release-key.asc).
Its OpenPGP fingerprint is `2223 066F 7B88 79D6 8763 1262 4025 2410 55F7 D0F7`.
It signs the checksums of each release on GitHub. The packages on apt.sokmo.io have another key, the
[Sokmo APT Signing Key](ops/provision/sokmo-archive-keyring.asc), `8597 670E 8529 2A56 A2DA FC9F 4B46 6E8D F9B5 96A7`.

Use the installer from a reviewed tag or commit. The signature authenticates the release assets,
so the installer itself must come from a trusted source. The installer requires `gpgv` and checks
`SHA256SUMS.sig` against the embedded key before reading the signed release tag or archive digest.
It refuses unsigned releases. To check a download yourself, take the key from your trusted checkout
and run these commands in the directory containing the checksums, the signature and what you downloaded.

```sh
gpg --dearmor < /path/to/sokmo/ops/sokmo-release-key.asc > release.gpg
gpgv --keyring "$PWD/release.gpg" SHA256SUMS.sig SHA256SUMS &&
    grep -Fx '# Sokmo v0.2.0' SHA256SUMS &&
    sha256sum --check --strict --ignore-missing SHA256SUMS
```

Replace `v0.2.0` with the expected tag. For the agent's list of parts, look for `# sokmo-agent agent-v0.23.0` instead.
For key rotation, update `ops/sokmo-release-key.asc`, the embedded key, the fingerprint in both release workflows and this document together. Obtain the updated installer from the reviewed release.

Maintainers must configure the Actions secret `RELEASE_SIGNING_KEY` in `sokmo-io/sokmo` with the
ASCII-armored private half of the Sokmo Release Signing Key (`…55F7 D0F7`, not the key of the
packages), usable in batch mode without a passphrase. Keep it out of the repository and limit release tag creation to trusted maintainers.
The publish job stops if it cannot sign and verify the checksums.
