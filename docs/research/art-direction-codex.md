# Sokmo — Art direction proposal

**I would build Sokmo around the idea of continuity.** A server stays running. A release replaces another. A failed deployment returns to the previous release. An agent takes over an operation from a human. Throughout all of this, there is a continuous thread.

That's a remarkably good foundation for a visual identity, especially given what *Sokmo* means.

The opportunity here is to create a piece of software that feels as deliberately designed as a physical instrument. Something people recognise from a cropped screenshot, even with the logo removed.

I'd explore three directions, with the first being my strongest recommendation.

---

# 01 — Continuous Thread

*An operational interface inspired by weaving, continuity and the Malaysian origins of Sokmo.*

This is the most distinctive direction, and the one I would personally pursue.

### The visual idea

Take inspiration from **songket**, the traditional Malaysian weaving technique in which supplementary metallic threads form patterns across a woven ground. The underlying construction is particularly interesting for a digital product. A continuous structure carries information, with significant events appearing as contrasting threads. [UNESCO's description of songket](https://ich.unesco.org/en/RL/songket-01505) illustrates the principle beautifully.

Translate that construction into a contemporary visual language. Commission a Malaysian textile designer to collaborate on the geometric system.

Avoid reproducing traditional ornamental patterns across the interface. Abstract the underlying logic of weaving.

- Vertical threads represent health checks.
- A horizontal thread represents continuity.
- Intersections represent deployments.
- A broken thread represents an interruption.
- A thread returning to its previous path represents a rollback.

The existing pulse strip becomes the foundation of the entire identity.

### Colour and typography

| Role | Colour | Hex |
|---|---|---|
| Background | Unbleached cotton | `#F4F2E9` |
| Primary ink | Deep forest | `#102D25` |
| Secondary surface | Warm linen | `#E9E7DC` |
| Brand accent | Burnished copper | `#A84D24` |
| Healthy | Botanical green | `#17644C` |
| Failure | Vermilion | `#C02D24` |
| Dark mode | Blackened forest | `#0C1D18` |

**Typography**

- **Bricolage Grotesque** — expressive display headings and large numbers.
- **Instrument Sans** — interface, tables, navigation and ordinary text.
- **IBM Plex Mono** — logs, addresses, hashes and technical metadata.

I'd commission a custom lowercase `sokmo` wordmark with interlocking strokes in the two `o` characters. The favicon would be a single folded thread forming an S.

### What the Overview looks like

Imagine a wide, warm-white canvas. A small wordmark in the top-left. Horizontal navigation. A thin green rule.

Then a large, confident statement:

> **All 14 sites are up.**
>
> 3 servers · Last checked 8 seconds ago

Beneath it, a full-width graphic made from fourteen aligned rows of health-check threads. This is live operational data, with the aesthetic quality of a woven textile.

Below that, the ordinary site directory.

```text
SITE                  SERVER       LAST 60 CHECKS                    RESPONSE

api.sokmo.io          kul-01       ▂▃▂▂▃▂▂▃▃▂▂▂▃▂▂▃▂▂▂▃▂▂▃▂▂▃▂▂▂      42 ms
app.sokmo.io          kul-01       ▂▂▂▃▂▂▂▃▂▂▂▂▂▃▂▂▃▂▂▂▂▂▂▃▂▂▂▃▂      38 ms
billing.example.com   sgp-02       ▃▃▂▃▃▄▃▃▂▃▃▃▃▃▂▃▃▃▃▄▃▃▂▃▃▃▃▃▂      91 ms
```

The actual design would use precisely drawn vertical strokes, subtle intersections and a fine continuous baseline.

Opening a site expands its individual thread into a detailed health history. Opening a deployment reveals the branching release path.

### Illustration and assets

- Intricate geometric line illustrations constructed on a consistent grid.
- Fine copper details over forest-green ink.
- Macro photography of actual woven material for the marketing site.
- Vector illustrations of servers, databases and release directories constructed from parallel lines.
- A bespoke family of geometric borders derived from the same thread system.

The result should feel like contemporary Malaysian graphic design with the precision of an engineering drawing.

### Motion character

Threads draw, intersect, separate and reconnect.

During deployment, one thread branches into the candidate release. Once `/up` succeeds, that thread becomes the active path. During rollback, the active path visibly returns to the previous release.

This could become Sokmo's most recognisable interaction.

**Personality:** Quiet, confident, culturally grounded, sophisticated.

**Risk:** Becoming overly decorative or looking like a lifestyle brand. The typography and information density must retain a strong engineering character.

---

# 02 — Relay

*An industrial control instrument for switching software releases.*

This is how I would evolve direction A.

I'd move beyond generic dark developer tooling and take inspiration from physical switching equipment, professional audio hardware, electrical distribution panels and industrial test instruments.

### The visual idea

Every site has an active circuit. Every deployment is a switch between two releases.

The signature graphic is a **mechanical changeover switch**.

```text
                  RELEASE 184
                  ──────────────●
                                ╲
                                 ●──────── PRODUCTION
                               
                  ──────────────○
                  RELEASE 185
```

When a new release is activated, the switch changes position. When a deployment rolls back, the switch returns.

It is an immediately understandable visualisation of the symlink swap.

### Colour and typography

| Role | Colour | Hex |
|---|---|---|
| Background | Carbon | `#151615` |
| Raised surface | Graphite | `#20211F` |
| Rules | Machined grey | `#42443F` |
| Primary text | Ceramic white | `#F0EFE8` |
| Brand accent | Safety orange | `#FF652B` |
| Healthy | Signal green | `#8FD99A` |
| Failure | Alarm red | `#FF6560` |

**Typography**

- **Archivo Expanded Black** — identification plates, screen titles and large numerals.
- **IBM Plex Sans** — general interface text.
- **JetBrains Mono** — technical values and compact labels.

### What the panel looks like

- Narrow, permanent left navigation.
- A numbered system of sections.
- Flush rectangular surfaces separated by hairline rules.
- Large condensed status typography.
- Small engraved-looking identification labels.
- Segmented meters with meaningful thresholds.
- Flush controls with confident pressed states.
- A fixed operational status bar along the bottom.

I'd remove most conventional dashboard cards. The entire screen should feel like one assembled instrument.

### Illustration and assets

This direction deserves a serious 3D budget.

Commission a bespoke **physical Sokmo appliance** as a fictional brand object.

A low-profile graphite enclosure, machined ventilation slots, orange mechanical switch, silkscreened labels, recessed connectors and a small segmented display.

Produce:

- Photorealistic product renders.
- Exploded mechanical views.
- Orthographic technical drawings.
- Macro shots of switches, connectors and indicator lights.
- Simplified vector equivalents for the application.

The appliance becomes the hero of sokmo.io. Its individual components become functional graphics inside the product.

### Motion character

Short, precise, mechanical.

Switches engage. Segments illuminate. Indicator blocks change state. Release paths connect. Nothing floats or bounces.

I'd even design an optional, extremely restrained sound set for deployment completion and failure, disabled by default.

**Personality:** Powerful, physical, technical, enthusiast-oriented.

**Risk:** Dark industrial dashboards are becoming a recognisable design trend themselves. The bespoke physical object and switching mechanism are what would make this direction ownable.

---

# 03 — The Daily Bulletin

*Infrastructure monitoring presented as a beautifully typeset live publication.*

This is how I would evolve direction B.

Think of a Swiss railway timetable, a financial newspaper, a technical publication and a contemporary digital design studio sharing an art director.

### The visual idea

Sokmo publishes a continuously updated account of your infrastructure.

The Overview is the front page. A deployment is a chronological report. An incident is a breaking headline. The audit log is the archive.

### Colour and typography

| Role | Colour | Hex |
|---|---|---|
| Background | Newsprint | `#F6F5EF` |
| Ink | Near black | `#161612` |
| Secondary ink | Warm grey | `#66665E` |
| Brand accent | International orange | `#E84B14` |
| Secondary accent | Ultramarine | `#2144B8` |
| Failure | Printing red | `#BC251C` |

**Typography**

- **Bodoni Moda** — exceptionally large editorial headlines.
- **Archivo** — navigation, directory listings and controls.
- **IBM Plex Mono** — metadata and logs.

The use of a high-contrast serif in a server panel would be deliberate and quite unexpected.

### What the Overview looks like

```text
SOKMO                                          SATURDAY / 19 DEC 2026
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

Everything is running.

14 sites online                 03 servers                 26 releases
────────────────────────────────────────────────────────────────────
01  Sites                                      02  Recent activity
```

The headline changes according to real conditions.

- **Everything is running.**
- **One site needs attention.**
- **Two deployments are in progress.**
- **Billing is back online.**

The headline is the largest element on the Overview, around 72–96px on a desktop. On operational screens, titles become considerably smaller.

### Illustration and assets

- Custom engraved illustrations of server infrastructure.
- Fine black-and-white halftone shading.
- Oversized chapter numbers.
- Editorial diagrams with numbered callouts.
- Small technical illustrations in the margins of deployment reports.
- A commissioned typographic masthead.

The marketing site could be particularly beautiful in this direction, with animated editorial spreads explaining deployment, SSH provisioning and agent access.

### Motion character

Rules extend across the page. Headlines reveal through restrained masks. Tables update in place. Illustrations assemble like technical plates.

No page-turn effects. No simulated paper folding.

**Personality:** Intelligent, unexpected, articulate, human.

**Risk:** Large typography consumes valuable space, and editorial layouts can become frustrating when managing hundreds of resources.

---

# 04 — Motion system for the application

Regardless of which concept wins, I would establish a clear distinction between **navigation motion, operational motion and brand motion**.

Operational motion deserves the most attention because it communicates what Sokmo is doing.

## Motion tokens

| Token | Duration | Easing | Use |
|---|---:|---|---|
| Immediate | 70ms | Ease-out | Button press, small control feedback |
| Fast | 120ms | `cubic-bezier(.2,0,0,1)` | Hover, selection, status changes |
| Standard | 180ms | `cubic-bezier(.2,0,0,1)` | Dropdowns, tabs, expanded rows |
| Spatial | 240ms | `cubic-bezier(.22,1,.36,1)` | Screen transitions, inspectors |
| Operational | 320ms | `cubic-bezier(.4,0,.2,1)` | Release switching, completed steps |
| Signature | 480ms | `cubic-bezier(.65,0,.35,1)` | First-run illustration, special completion states |

No elastic easing. No overshoot. No animation should prevent an operator from immediately interacting with the next screen.

## Screen transitions

| Transition | Behaviour |
|---|---|
| Overview → Site | The selected site's pulse expands into the site health graphic. Its name remains visually anchored. 220ms. |
| Site → Deployment | The selected deployment row becomes the detail header. The timeline and log appear together. 200ms. |
| Deployment → Site | Reverse the transition and restore the exact scroll position and selected row. |
| Site → Processes / Env | Keep the site header stationary. Crossfade the content over 120ms. |
| Server → Provisioning | Expand the server identity into a seven-stage vertical sequence. 240ms. |
| Agents → Audit entry | Open a right-side inspector over 180ms. Preserve the audit table underneath. |

Keep navigation, breadcrumbs and persistent controls stationary wherever possible.

Rapid consecutive navigation should cancel unfinished transitions.

## Deployment animation

This is where I would spend the most design effort.

The deployment detail screen has three regions:

1. A release diagram across the top.
2. A step timeline on the left.
3. A live log on the right.

The release diagram tells the visual story. The timeline provides the precise operational state. The log supplies the evidence.

### State sequence

| Event | Visual response |
|---|---|
| Deployment requested | Candidate release appears as an outlined path. |
| Artifact downloaded | Its identifier becomes solid and readable. |
| Symlink swapped | The active path moves to the candidate release over 320ms. |
| systemd restarting | A small progress indicator appears beside the process. |
| Checking `/up` | Health-check marks appear as results arrive. |
| Health check passed | The new path settles into the healthy state. |
| Health check failed | The failed step turns red immediately. The relevant log section opens. |
| Rollback started | A return path appears toward the previous release. |
| Rollback confirmed | The diagram restores the previous active path and displays the actual health result. |

Crucially, the animation follows confirmed backend events.

Never animate a successful rollback before the server has confirmed it. Never visually imply that the old release is serving healthy traffic simply because the symlink has been restored.

The final screen should be capable of showing both:

**Deployment #185 — ROLLED BACK**

**Production — UP · Release #184**

Those are two separate truths.

## Server provisioning

Design a bespoke seven-stage illustration that progressively assembles as the seven real provisioning stages complete.

For Continuous Thread, the server is constructed from seven groups of parallel strokes.

For Relay, seven physical components of the appliance come together.

For The Daily Bulletin, seven labelled parts of an engineering illustration are revealed.

Each completed stage adds its component over 250–350ms. The current stage has a restrained active indicator. Future stages remain visible in outline.

Use the actual provisioning events to control progression. Avoid invented percentage estimates.

If someone opens the page halfway through provisioning, render the completed stages immediately. Do not replay the sequence.

## Live pulse behaviour

The pulse is potentially Sokmo's most valuable visual asset.

I'd make it exceptionally well considered.

- Exactly 60 checks, with a visible time range.
- Square-ended strokes, approximately 2px wide with 2px gaps at normal density.
- A shared latency scale across comparable sites.
- A clearly marked ceiling for unusually slow responses.
- A distinct red failure mark, independent of latency height.
- A visible gap or hollow mark for missing data.
- A copper deployment marker above the relevant check.

When a new check arrives, shift the existing strip by one position over 160ms and reveal the newest stroke over 120ms.

**Do not animate the entire pulse continuously.** A healthy, idle server panel should be visually still between events.

Hovering or keyboard-focusing a check reveals its timestamp, latency, HTTP outcome and associated release. A shared vertical cursor across sites makes simultaneous incidents much easier to diagnose when their timestamps align.

## Live logs

- Append text immediately.
- No typewriter effect.
- No entrance animation per line.
- Follow the stream only while the operator is at the bottom.
- If the operator scrolls upward, show a small **38 new lines ↓** control.
- Preserve text selection during updates.
- Permanently highlight the failed step and provide a link to the relevant log line.

## Reduced motion

With `prefers-reduced-motion: reduce` enabled:

- Remove spatial transitions and line-drawing animations.
- Replace animated progress indicators with static active states and elapsed time.
- Update pulse strips in place.
- Disable decorative looping animation.
- Make operational state changes immediately readable.
- Keep all information available through text, shape and colour.

I would also include an application preference for **Full / Reduced / System**.

---

# 05 — Assets worth commissioning

I'd allocate the graphics budget to a coherent, reusable system. Every illustration should look as though it came from the same designer's drawing board.

The following assumes Continuous Thread wins.

| Asset | Quantity | Art direction |
|---|---:|---|
| Custom wordmark | 1 family | Lowercase geometric lettering with interlocking strokes and carefully drawn optical spacing. |
| Symbol | 1 family | A continuous folded S, simplified separately for 16px, 32px and large formats. |
| Logo animation | 3 versions | A single thread draws the symbol, then resolves into the wordmark. A 1.2s marketing version, 600ms compact version and static version. |
| Operational icons | 40–50 | Custom 20px grid, consistent stroke weight, squared terminals and distinctive crossing geometry. |
| Status symbols | 10–12 | Healthy, failed, degraded, unknown, pending, running, cancelled, rollback and related states. Recognisable in monochrome. |
| Pulse component | 1 responsive system | Compact list strip, expanded health chart and multi-site overview sharing the same construction. |
| Release diagram | 1 interactive system | Previous, candidate and active release paths with real deployment state transitions. |
| Provisioning illustration | 7 stages | An axonometric server built progressively from groups of parallel strokes. |
| Technical illustrations | 8 | SSH connection, CI artifact, symlink, systemd, PostgreSQL, environment variables, health checks and MCP. |
| Empty state illustrations | 6 | Small, precise, single-colour line compositions with one copper detail. |
| Geometric patterns | 8–12 | Original woven constructions created with a Malaysian textile designer. Used selectively. |
| Material textures | 3 | Fine cotton grain, printed ink and metallic thread. Primarily for the marketing site. |
| Hero artwork | 1 interactive scene | Hundreds of threads converge into the Sokmo symbol before resolving into live infrastructure data. |
| Marketing photography | 6–10 shots | Extreme macro photographs of interwoven green and copper thread, with controlled studio lighting. |
| Social and release artwork | 1 template family | Generative woven compositions that vary by version number or release identifier. |

### Empty states should have individual ideas

| Screen | Illustration |
|---|---|
| No servers | An unfinished server enclosure with its first thread waiting to be connected. |
| No sites | An empty loom-like grid with a single starting point. |
| No deployments | Two release paths waiting for their first connection. |
| No processes | A neatly coiled continuous line beside an empty process register. |
| No agents | Two separated terminals with an unconnected thread between them. |
| No audit events | An empty chronological ledger with a single fine horizontal line. |

All six should share a common size, perspective and level of detail.

### A particularly worthwhile asset for MCP

Build a custom diagram showing the relationship between agents, permissions and infrastructure.

```text
Claude Code ─────┐
                 ├── MCP ─── Permission boundary ─── Sites
Codex ───────────┘                               ├── Logs
                                                  └── Deployments
```

An operator inspecting an audit event can see exactly which route was used, which token authorised it and which resource was affected.

An agent-initiated rollback should have a visible, traceable identity throughout the application.

That is a genuinely interesting product differentiator to illustrate. I'd avoid robot mascots and AI sparkles entirely.

---

# 06 — References worth studying

These are the references I would put into the creative brief. Each has a specific lesson for Sokmo.

## Award-winning and experiential websites

### 1. [In Pieces — Bryan James](https://www.cssdesignawards.com/wotm/in-pieces/26171/)

CSS Design Awards Website of the Month, March 2015.

Thirty endangered species constructed from the same number of geometric pieces.

**Borrow:** The discipline of generating an entire visual universe from a single construction rule. Sokmo could build its identity from a consistent system of strokes and intersections, from the favicon through to the largest marketing illustration.

### 2. [Girard-Perregaux Casquette — Immersive Garden](https://www.cssdesignawards.com/sites/girard-perregaux-casquette/45873/)

CSS Design Awards Website of the Day, July 9, 2024.

An immersive product microsite combining animation, WebGL and a 3D film for a distinctive digital watch.

**Borrow:** The art direction of a precisely manufactured physical object. Particularly relevant if Relay wins. Treat a fictional Sokmo appliance with the same photographic and material attention as a luxury timepiece.

### 3. [VanMoof — Resn](https://assets.awwwards.com/awards/gallery/2020/10/resn-vanmoof.pdf)

An interactive digital product launch with 3D features, component exploration and a subsequent product-shopping experience.

**Borrow:** Allowing people to explore individual components of one coherent object. On sokmo.io, visitors could explore deployments, processes, database management and agent access through different parts of the same interactive system.

### 4. [Stripe — The interactive globe](https://stripe.com/blog/globe)

Stripe's engineering and design account of creating its interactive 3D globe.

**Borrow:** One extraordinary visual explaining the scale and nature of a product. Sokmo's equivalent could be a woven field of infrastructure health checks that responds to real or simulated operational events.

The lesson is particularly valuable because Stripe's globe has a clear relationship to its business.

### 5. [The Pudding — Visual storytelling](https://pudding.cool/process/how-to-make-dope-shit-part-3/)

An excellent reference for communicating complex information through evolving graphics.

**Borrow:** Keep one illustration in view while the narrative advances through different states. On the marketing site, a single deployment diagram could explain artifact delivery, release activation, health checking and rollback as the visitor scrolls.

## Best-in-class operational products

### 6. [Linear — How we redesigned the Linear UI](https://linear.app/now/how-we-redesigned-the-linear-ui)

**Borrow:** The careful control of visual hierarchy, navigation density, alignment and typographic emphasis. Study how much attention Linear pays to the relationship between application chrome and actual content.

Apply that discipline underneath Sokmo's more expressive identity.

### 7. [GitHub Actions — Workflow run logs](https://docs.github.com/en/actions/how-tos/monitor-workflows/use-workflow-run-logs)

**Borrow:** Automatically expanding failed steps, searchable logs and permanent links to individual log lines.

A deployment interface earns trust through how effectively it handles the moment something breaks.

### 8. [Grafana — Shared crosshair and tooltip behaviour](https://grafana.com/docs/grafana/latest/visualizations/dashboards/build-dashboards/modify-dashboard-settings/)

**Borrow:** Synchronised inspection across multiple charts.

Apply this to the Overview pulse strips. Hovering over a failure at 14:32 should let an operator inspect what happened across every other site at approximately the same moment.

This small interaction could turn Sokmo's signature graphic into a genuinely excellent diagnostic tool.

---

# 07 — How I would art-direct sokmo.io

The marketing site is where I'd give the creative team considerably more freedom.

For Continuous Thread, I'd commission a scroll-driven experience with five chapters.

| Chapter | Visual experience |
|---|---|
| **01 — Always.** | A single copper thread crosses an enormous dark-green canvas and forms the Sokmo wordmark. |
| **02 — Your infrastructure.** | The thread multiplies into a field of health-check strokes, then resolves into the actual Overview interface. |
| **03 — Deploy with confidence.** | One thread separates into two release paths. A health check fails. The previous release is restored. |
| **04 — Give your agents access.** | Additional threads connect a coding agent to permitted tools. An audit record appears beside the interaction. |
| **05 — Yours to run.** | The entire composition resolves into a concise self-hosting invitation, installation instructions and GitHub link. |

The most memorable moment would be the failed deployment.

Most infrastructure products demonstrate their happy path. Sokmo could demonstrate its ability to recover gracefully. Let visitors deliberately trigger a broken release in an isolated interactive simulation and watch the rollback happen.

That is a much stronger expression of *always up* than a generic uptime claim.

---

# 08 — My recommendation

## Choose Continuous Thread

My subjective assessment:

| Direction | Distinctiveness | Daily usability | Brand ownership | Marketing potential |
|---|---:|---:|---:|---:|
| A — Console | 6/10 | 9/10 | 6/10 | 7/10 |
| B — Drafting table | 8/10 | 7/10 | 7/10 | 9/10 |
| **Continuous Thread** | **10/10** | **9/10** | **10/10** | **10/10** |
| Relay | 8/10 | 9/10 | 8/10 | 10/10 |
| The Daily Bulletin | 9/10 | 7/10 | 8/10 | 9/10 |

I'd retain some of the thinking from both existing directions.

- From **A**, keep information density, disciplined alignment, technical typography and decisive status treatments.
- From **B**, keep the horizontal navigation, strong editorial hierarchy and large status sentence.
- From **Continuous Thread**, take the visual identity, palette, illustrations and motion language.

The resulting product would be a precise engineering tool with an unusually personal identity.

It also gives Sokmo Cloud a natural future brand extension. The self-hosted product could use a predominantly linen-and-forest identity, while Cloud introduces a more prominent metallic thread and richer compositions. Both would clearly belong to the same family.

## How I would allocate the creative budget

| Area | Allocation |
|---|---:|
| Core product design and interaction | 30% |
| Bespoke identity and graphic system | 20% |
| Operational diagrams and data visualisation | 20% |
| Marketing art direction and interactive experience | 20% |
| Motion refinement, accessibility and performance | 10% |

I'd prototype the deployment detail screen before commissioning the full asset library. If the selected direction can make a complicated failed deployment both beautiful and immediately understandable, it deserves to become the product's identity.

---

# 09 — The three biggest mistakes to avoid

### 1. Spending the animation budget on navigation

An impressive 700ms screen transition becomes a punishment when someone performs it fifty times a day.

Keep ordinary navigation under roughly 250ms. Spend the creative effort on explaining operational changes, particularly release activation, rollback and provisioning.

### 2. Making decoration compete with operational state

If twelve things are glowing, moving or changing colour, an actual incident has nowhere to go visually.

Reserve the highest visual contrast for actionable information. Keep healthy states quiet. Make failures unmistakable. Ensure unknown and stale monitoring states cannot be mistaken for healthy ones.

The application should feel almost motionless when everything is working.

### 3. Designing exclusively for the impressive screenshot

A gorgeous Overview containing three sites, perfect domain names and a successful deployment is easy.

Test the design with:

- 200 sites across 30 servers.
- A 90-character domain name.
- Three simultaneous deployments.
- A failed rollback.
- A disconnected monitoring stream.
- Thousands of log lines.
- An agent performing an unexpected production operation.
- A tired operator using a 13-inch laptop at 3am.

Every graphic needs to survive those conditions. Decorative assets should load independently of essential controls, and the panel should remain fully operational without WebGL or external asset services. This matters especially for a self-hosted product.

---

**My creative brief in one sentence:**

Design Sokmo as a beautifully engineered Malaysian software instrument, with a single continuous thread running through its identity, its data and its behaviour.

That is a direction I could imagine winning design awards while still being a server panel I would happily use every day.