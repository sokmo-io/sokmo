# When a page needs to react again

Review for [#1046](https://github.com/sokmo-io/sokmo/issues/1046). The page checks now reject missing
list keys, assignments to outer variables in render callbacks, invalid memo dependencies and circular
imports. The sidebar, phone menu, layout and search read the same destinations from
`components/navigation.ts`. The sidebar can open search without search importing the sidebar.

Before the change, `react/jsx-key` found two places in the panel and ten in tests.
`react/immutability` found two, `react/use-memo` one and `import/no-cycle` both ends of one cycle.
All four checks now pass.

## Hook dependencies

`react/exhaustive-deps` stays off. Several effects should run only when a page opens or a value changes.
Adding everything they read could move focus while someone types or replace a draft on each refresh.

The 42 original reports are grouped by reason below. Paths start at `resources/js/`.

### Narrow dependencies chosen on purpose

| File and hook or effect | Reason |
|---|---|
| `components/StatusIncidents.tsx` opens Tell visitors, `components/site/useSiteShortcuts.ts` runs `useAskedInAddress`, and `pages/Sites/Environment.tsx` opens the editor or paste dialog | A refresh must not repeat a command from the address. |
| `components/Toast.tsx` reads the first flash message | A listener already handles later messages. |
| `components/notifications/ChannelRules.tsx` builds the time zone list | Only the opening zone might be missing from the browser’s list. |
| `pages/Settings/Security.tsx` focuses the setup heading and `pages/Sites/Environment.tsx` focuses the first field | Moving focus again would interrupt typing. |
| `pages/Settings/Team.tsx` resets the role, `pages/Sites/Php.tsx` resets the draft and `pages/Sites/Settings.tsx` updates untouched fields | Refreshing unchanged saved values must preserve local edits. |
| `components/deploy/useLogScroll.ts` reports a hold in `useLogTail` and `components/logs/LogReader.tsx` uses `hold` and the `onHold` effect | The parent only needs to know when reading pauses or resumes. |
| `components/deploy/useLogScroll.ts` watches the size of the box and its rows | The observer stays attached until the box disappears or following stops. |
| `components/deploy/useLogScroll.ts` scrolls to a picked match | Only a new selection should move the reader away from a manual scroll position. |
| `hooks/useSitesPoll.ts` reloads an incomplete list | Rebuilding the same field list must not trigger another reload. |
| `pages/Audit/Index.tsx` merges pages in `useDiary` | Watching the remembered result would trigger another merge. |
| `pages/Sites/Show.tsx` runs `useSpokenStatus` | Renaming a site does not change its status. |

### Harmless reports

| File and hook or effect | Reason |
|---|---|
| `components/CommandPalette.tsx` records visits and reads recent pages | Both callbacks belong to the same history for the life of the workspace. |
| `pages/Audit/Index.tsx` saves the diary in `useDiary` and `pages/Sites/Php.tsx` reports and clears unsaved changes | The setters stay the same throughout editing or navigation on the page. |
| `components/SitesList.tsx` filters rows and builds server links | `statusFilter` determines the filter and `home?.id` determines the destination. |
| `components/charts/LineChart.tsx` splits readings into runs | The dependencies cover each clock field, including the reading interval `every`. |
| `pages/Deployments/Show.tsx` announces step changes | The sorted steps come entirely from the tracked steps. |
| `components/database/NewPassword.tsx` reports completion and `pages/Sites/Redis.tsx` runs `useNews` | The change ID and state identify completion so the message uses current details. |
| `components/CommandPalette.tsx` runs a waiting command | When the index loads, Enter uses the current command and permissions. |
| `components/PasskeyButton.tsx` starts conditional sign-in | The pending prompt reads the latest checkbox value through a ref. |
| `components/deploy/useLogScroll.ts` follows new lines | The effect already tracks the last line, follow mode and virtual scrolling. |
| `pages/Deployments/Show.tsx` follows a step link | Live polls fetch steps and log lines together. |
| `components/CommandPalette.tsx` builds commands | A fresh empty team list only repeats the calculation. |

### Faults

| File and hook or effect | Reason |
|---|---|
| `components/php/Extensions.tsx` opens a linked Add question | An unsent question could offer an extension after it was installed or the page locked. |
| `pages/Sites/Php.tsx` reports completion | Two consecutive changes could share the same busy state. |
| `pages/OAuth/Allowed.tsx` schedules the return to the app | The timer could retry a failed Continue without another click. |
| `hooks/useChanges.ts` runs `useChangedKeys` | A list change can cancel the timer that clears a row’s highlight. |

## How to see the faults

1. **PHP extensions, repaired.** Follow an Add link from the site to PHP. Leave the question open
   while someone else turns the extension on. When a refresh brings the new list, the old question
   used to stay. Until you press Add, the question follows the available choices and closes when none
   remain or the site locks. If another change starts after you press Add, the refusal stays visible
   until you close the question. Add stays disabled while the site is locked.
2. **PHP completion, repaired.** Watch a settings change. Let it finish and an extension install start
   before the next refresh. When the install finishes, the message used to say the values changed.
   It now names the extension.
3. **Return to an app, repaired.** Allow access and immediately press Continue. If the request fails
   before 1.5 seconds have passed, wait without clicking. The original timer used to send a second
   request. The page now waits for another click.
4. **Row highlight, left open.** On Deploys, watch a queued deploy start. While its row is highlighted,
   filter by its site. If the result comes back within 1.2 seconds and removes another site’s rows
   without changing any remaining status, the filter cancels the timer and sets no new one. The tint stays
   until another status changes or the list unmounts. This also affects other lists using `useChangedKeys`.
   The callback still sees current values. The timer and the comparison share an effect but need
   different triggers.

The three repairs and the shared `picked` flag in the log reader leave 35 reports.

## Nearby checks

- A question opened by hand in `components/php/Extensions.tsx` can also outlast a change to the
  extension list or a lock. Choose an extension in the picker and leave the question open while
  another person turns it on. That choice lives in local state and has no `add` parameter.
  The repair covers only the linked question.
- The database password and Redis watchers already track the change ID as well as its state.
  Neither relies on a busy flag alone. The other sign-in and app approval pages have no similar
  automatic return timer.
- The deploy page fetches steps and log together while a deploy runs. No poll replaces just
  the steps on that page. Revisit the step link if those responses are split.

## Clocks read while a page renders

`react/purity` is on. It found nine places in six files:

| File | Decision |
|---|---|
| `pages/Agents/Index.tsx`, three places | Fault, repaired with `useNow`. |
| `components/WhereItStopsCard.tsx` | Fault, repaired with `useNow`. |
| `components/site/SiteHeader.tsx` | The day of Watch now comes from the same clock as the Protection tab below it. |
| `pages/Overview.tsx` | Allowed there: the time belongs to the moment when the summary came. |
| `pages/Sites/Logs.tsx`, two places | Allowed there: only the day in the name of a download. |
| `components/charts/Heatmap.tsx` | Allowed there: without a day there is nothing to draw. |

## State set in an effect

`react/set-state-in-effect` stays off. One of its 28 places was a fault. The others are meant, and a reason beside each
of them would say the same again and again.

| Places | Reason |
|---|---|
| `components/SiteDomains.tsx`, `hooks/useOnDemand.ts`, `hooks/useProtection.ts`, `pages/Sites/Logs.tsx` | They start a request, and the state says that it runs. |
| `components/StatusIncidents.tsx`, `components/deploy/LogViewer.tsx`, `components/php/Extensions.tsx`, `pages/Sites/Environment.tsx` | They do what the address asks for. |
| `components/appearance/ColourField.tsx` (two), `components/database/Logins.tsx` (two), `components/database/NewPassword.tsx`, `pages/Notifications/Index.tsx`, `pages/Sites/Php.tsx`, `pages/Sites/Settings.tsx` | A draft, an error or a secret follows a saved value or a window that opens or closes. |
| `components/CommandPalette.tsx`, `components/appearance/KeepTrial.tsx`, `components/overview/LookCard.tsx` | Something waited for the new page, such as the focus, and is done now. |
| `components/AppSidebar.tsx`, `components/Tip.tsx`, `components/Toast.tsx` (two), `components/charts/CellGrid.tsx` (two) | They follow what is on the screen, such as a button that is gone or the number of columns. |
| `components/server-setup/useServerSetup.ts`, `hooks/useLogStream.ts` | A short wait before the next step, and lines that waited during a pause. |
| `components/protection/Checks.tsx` | Fault, repaired. The repair is an effect for each limit, so the rule now counts 29. |

## Refs used while a page renders

`react/refs` stays off. It reports 100 times on 63 lines in 22 files, and none of them is a fault that a person can
meet. State in their place would draw the page twice, or show the wrong frame first.

| Places | Reason |
|---|---|
| `components/Dialog.tsx`, `components/PasskeyButton.tsx`, `components/PickSurface.tsx`, `components/database/AppLogin.tsx`, `components/deploy/LogViewer.tsx`, `hooks/useHotkeys.ts`, `hooks/useLiveHold.ts`, `hooks/useLogStream.ts`, `pages/Audit/Index.tsx` | A listener or a timer reads the newest value without starting again. |
| `components/Menu.tsx`, `components/PickSurface.tsx`, `components/database/Logins.tsx`, `components/site/RestartDialog.tsx`, `hooks/useSurface.ts`, `pages/Audit/Index.tsx` | What was shown last stays while it leaves, or until the reader is back. |
| `components/charts/Bars.tsx`, `components/charts/LineChart.tsx`, `components/logs/TimeStrip.tsx` | The scale of a chart stays while the readings fit it. |
| `components/PickSurface.tsx`, `components/charts/morph.ts`, `components/deploy/LogViewer.tsx`, `components/deploy/useLogScroll.ts`, `hooks/useChanges.ts`, `hooks/useListMotion.ts`, `pages/Audit/Index.tsx` | They compare with the last render, so that the first frame with new data is right. |
| `components/arrival/ArrivalDialog.tsx`, `components/github/Registration.tsx` | The ref is used once for the first state, or only after a press. |

React may throw a render away inside `useDeferredValue` or a transition. `useMorph` would then not start its move, and
no chart stands in such a part today. Look at this again before one does.

## Values that TypeScript calls missing

`typescript/no-non-null-assertion` stays off. It finds 97 places outside the tests and 1,520 in them, where a missing
value fails the test as it should. Of the 97, one hid a value that can be missing: the line of a release note in
`components/PanelUpdate.tsx`. The others stand below a check that TypeScript cannot follow, such as a filter before a
`map`, a condition kept in a variable, or a list with an entry for each case of its type.

## The faults of the second half

1. **Access token.** Open AI clients as somebody who may not manage it, with a token that expires soon, and wait. The
   token still looked valid after its time. The mark "Used in the last hour" stayed too, beside a time that went on to
   "2 hours ago". For an owner or admin the page asks for news every 10 seconds, which hid both.
2. **Age of a reading.** Open the Overview of a site that is down and lose the connection to the panel. A reading older
   than ten minutes says its age only when the card is drawn again, so it still looked new.
3. **Limits of Protection.** Change the limit of the whole site and do not save it. Then raise the sign-in limit in the
   notice above, or let somebody else save it. The first number went back without a word. Each number now follows only
   its own limit.
4. **Release notes.** A note with a line separator (U+2028) inside a line stopped the page that shows it. The line is
   now read to its end.

In `pages/Sites/Php.tsx` a saved change still replaces every value that somebody else is editing. That is left open: the
values belong together, and the page only asks for news while a change runs.
