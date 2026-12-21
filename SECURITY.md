# Security policy

Sokmo runs as root on your servers through its agent, so we treat security reports as the most
important issues we get.

## Reporting a vulnerability

Please report it privately, not in a public issue or pull request:

- Use GitHub's private reporting: **Security → Report a vulnerability** on
  [sokmo-io/sokmo](https://github.com/sokmo-io/sokmo/security/advisories/new).

Include what you found, how to reproduce it, and the version (panel commit and `sokmo-agent version`).
We reply within a few days, keep you updated while we fix it, and credit you in the advisory unless you
ask us not to.

## Supported versions

Sokmo is in early development. Fixes go into the latest panel release and the latest `sokmo-agent`
package on apt.sokmo.io; please update to them.
