# How similar panels are licensed

> Checked 2026-12-19 from each repository's LICENSE file (GitHub API). For PRD Q1.

| Project | License | Notes |
|---|---|---|
| Coolify (`coollabsio/coolify`, ~68k stars) | **Apache-2.0** | Started as **AGPL-3.0** and changed to Apache-2.0 on 2022-08-08 (commit "Changing license"). The README says it is fully free and open source with an optional managed service, Coolify Cloud, and that "nothing is locked behind a paywall". It is funded by Cloud subscriptions and sponsors (VPS providers such as Hetzner and Contabo). |
| Dokploy (`Dokploy/dokploy`) | **Apache-2.0 + proprietary directory** | Code under `/proprietary` uses `LICENSE_PROPRIETARY`; the rest is Apache-2.0 (open core). Copyright is held by Dokploy Technology, Inc. |
| CapRover | Apache-2.0 | Copyright is held by BigZee Ventures LLC. |
| Dokku | MIT | |
| Kamal (Basecamp) | MIT | |

## What this means for Sokmo

- None of these uses a restrictive license today. Coolify moved away from AGPL and still sells Cloud. Its protection is the brand, trust and the convenience of the hosted service, not the license.
- **Changing a license goes one way more easily than the other:**
  - AGPL can become Apache later, as Coolify did, if the owner holds the copyright to every line. Outside contributions need a CLA for that.
  - Apache cannot be taken back. Every version released under Apache stays Apache.
- **Some companies ban AGPL internally.** That lowers adoption and contributions from companies, but matters little to solo developers.
- **The name is protected separately:** a trademark on "Sokmo" stops a fork from using the name under any license.

## Options

| Option | Protects Cloud income | Adoption | Later flexibility |
|---|---|---|---|
| AGPL-3.0 + CLA | High | Medium | High: can relax to Apache later |
| Apache-2.0 (Coolify) | Low: brand only | High | Low: cannot tighten later |
| Apache-2.0 + proprietary folder (Dokploy) | Medium | High | Medium; "open core", with paid-only features |
