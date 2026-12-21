# One-click marketplaces for installing the Sokmo panel

Researched 21 Dec 2026 for issue #53. Programs change often: check each provider's current vendor pages before applying.

| Provider | Program | Open to outside vendors? | How an app is packaged | Fit for Sokmo |
|---|---|---|---|---|
| DigitalOcean | Marketplace 1-Click Apps | Yes: "Become a Vendor", then the Vendor Portal | A snapshot built with Packer from the `marketplace-partners` template (Ubuntu 24.04, $6 size); must pass `cleanup.sh` and `img_check.sh` | Good. First target |
| Vultr | Vultr Marketplace | Yes: verified vendor form, then the Marketplace section of the customer portal | A snapshot, or (recommended) an "imageless" app built from cloud-init vendor data | Very good: the imageless route is just our installer in cloud-init, nothing to rebuild per release |
| Akamai (Linode) | Marketplace, now "Quick Deploy Apps" | Yes: registration form, then a review of the code on GitHub | A StackScript (Bash), usually with Ansible playbooks, in Akamai's marketplace-apps repository | Good: the installer maps onto a StackScript |
| Hetzner | Cloud Apps | No, for now: the `hetznercloud/apps` repository is not taking new apps | Snapshot built with their `build.sh`, usable as a private template | Later. Users can still run the one-line installer or cloud-init |
| Hostinger | Open-source partners ("deploy in one click" button) | Yes, as a README button with a referral commission | Docker Compose apps on Hostinger VPS | Poor fit: Sokmo installs without Docker |
| Contabo | Free 1-click apps (n8n, Nextcloud, GitLab, WireGuard) | No public submission process found | Images chosen at order time; cloud-init on Cloud VPS and VDS | Use cloud-init with the installer; ask Contabo directly |
| OVHcloud | OVHcloud Marketplace | Yes, but for SaaS and PaaS offers, not VPS images | Partner listing | Not a fit for a self-hosted panel image |
| UpCloud | No one-click app program found | Unknown | Cloud-init on servers | Use cloud-init with the installer |

## What Sokmo needs first

1. The one-line installer and panel updates (#6), because every route above runs it.
2. A first-boot step: per-server secrets (`APP_KEY` and the rest) created on the server, never baked into an image; domain and HTTPS; the owner setup link written to a 0600 file and shown in the login message.
3. A cloud-init snippet in the docs, which covers Hetzner, Contabo, UpCloud and any other provider without a marketplace.

## Suggested order

1. Cloud-init snippet in the docs (works everywhere, no review).
2. Vultr imageless app (lowest upkeep).
3. DigitalOcean 1-Click App.
4. Akamai Quick Deploy App.
5. Hetzner when its app repository opens again.

## Sources

- DigitalOcean: [marketplace-partners](https://github.com/digitalocean/marketplace-partners), [droplet-1-clicks developer guide](https://github.com/digitalocean/droplet-1-clicks/blob/master/DEVELOPER-GUIDE.md), [vendor guidelines](https://marketplace.digitalocean.com/vendors/guidelines-resources)
- Vultr: [Marketplace vendor docs](https://docs.vultr.com/platform/marketplace-vendor), [build an image from vendor data](https://docs.vultr.com/platform/marketplace/build-images/build-an-image-from-vendor-data)
- Akamai: [Marketplace developers](https://www.linode.com/docs/products/tools/marketplace/developers/), [sample app development guide](https://github.com/linode-solutions/marketplace-partners-sample-app/blob/main/docs/DEVELOPMENT.md)
- Hetzner: [hetznercloud/apps](https://github.com/hetznercloud/apps), [Cloud Apps overview](https://docs.hetzner.com/cloud/apps/overview/)
- Hostinger: [open-source partners](https://www.hostinger.com/ca/open-source-partners)
- Contabo: [cloud-init](https://contabo.com/en-us/cloud-init), [1-click apps announcement](https://www.vpsbenchmarks.com/announcements/contabo-free-1-click-apps-for-n8n-nextcloud-gitlab--wireguard-available-on-all-vps-and-vds-plans-01)
- OVHcloud: [Marketplace](https://www.ovhcloud.com/en-sg/discover-marketplace/)
