import { router } from '@inertiajs/react';
import { useId, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { Segmented } from '@/components/Segmented';
import { useNow } from '@/hooks/useNow';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { cn } from '@/lib/cn';
import { formatChoice, formatList, formatNear, plural } from '@/lib/format';
import { called, canChoose, keeper, TIMES, withNeeds } from '@/lib/phpExtensions';
import type { PhpExtension, PhpExtensions, SiteDetail } from '@/types/models';

export type Change = { add: string[]; remove?: undefined } | { remove: string[]; add?: undefined };

interface ExtensionChange {
    site: SiteDetail;
    version: string;
    all: PhpExtensions;
    neighbours: number;
    /** When the temporary ones that the site has end. */
    until?: string;
    change: Change;
    locked: boolean;
    onStart: () => void;
}

/** Asks before extensions come or go, and shows what happens on the server. */
export function ChangeExtensions({
    change,
    close,
    ...about
}: Omit<ExtensionChange, 'change'> & {
    /** Null closes it. */
    change: Change | null;
    close: (done: boolean) => void;
}) {
    const { open, shown, round, opened } = useOpening(change && { ...about, change }, close);
    return (
        <Dialog
            open={open}
            onClose={() => opened.close(false)}
            locked={opened.busy}
            size="lg"
            {...(shown ? question(shown) : { title: 'Change the extensions' })}
        >
            {shown && <ExtensionsForm key={round} {...shown} {...opened} />}
        </Dialog>
    );
}

/** The title of the dialog and the line below it. */
function question({ site, all, change }: ExtensionChange) {
    const ids = change.add ?? change.remove;
    const what = formatList(called(all, ids));
    const chosen = all.list.filter((one) => ids.includes(one.id));
    return {
        title: change.add ? `Add ${what} to ${site.name}?` : `Remove ${what} from ${site.name}?`,
        // Of several, the names have to do.
        description: chosen.length === 1 && [chosen[0]!.about, change.add && chosen[0]!.note].filter(Boolean).join(' '),
    };
}

function ExtensionsForm({
    site,
    version,
    all,
    neighbours,
    until,
    change,
    locked,
    onStart,
    busy,
    setBusy,
    close,
}: ExtensionChange & Opened<[done: boolean]>) {
    const adds = change.add !== undefined;
    const ids = change.add ?? change.remove;
    const [minutes, setMinutes] = useState('60');
    const [errors, setErrors] = useState<Record<string, string>>({});
    const why = useId();
    const now = useNow(30_000);
    const server = site.server_name ?? 'The server';
    const come = adds ? withNeeds(all, ids) : [];
    const along = come.filter((one) => !ids.includes(one.id)).map((one) => one.called);
    const slow = come.filter((one) => one.kind === 'temporary');
    const what = formatList(called(all, ids));
    const stays = adds ? null : ids.map((id) => keeper(all, id)).find((name) => name !== null);
    const lacking = come.filter((one) => !one.available).map((one) => one.called);
    const has = all.list.filter((one) => canChoose(one) && one.on);

    function send() {
        router.put(
            `/sites/${site.id}/php-extensions`,
            { ...change, ...(slow.length > 0 && { minutes: Number(minutes) }) },
            {
                preserveScroll: true,
                onStart: () => {
                    onStart();
                    setBusy(true);
                    setErrors({});
                },
                onSuccess: () => close(true),
                onError: setErrors,
                onFinish: () => setBusy(false),
            },
        );
    }

    const refused = whyNot(all, stays, lacking, server, version);

    return (
        <div className="flex flex-col gap-4 text-[12.5px]">
            {refused ? (
                <div id={why}>
                    <Banner tone="info">{refused}</Banner>
                </div>
            ) : (
                <>
                    {slow.length > 0 && (
                        <HowLong
                            xdebug={slow.some((one) => one.id === 'xdebug')}
                            many={slow.length > 1}
                            minutes={minutes}
                            ends={new Date(now + Number(minutes) * 60_000).toISOString()}
                            already={until}
                            onChange={setMinutes}
                        />
                    )}
                    <Picture
                        site={site}
                        version={version}
                        server={server}
                        adds={adds}
                        has={has}
                        come={come}
                        go={adds ? [] : ids}
                        neighbours={neighbours}
                    />
                    <p className="leading-relaxed text-pretty text-fg-2">
                        {along.length > 0 && `${what} needs ${formatList(along)}, so it comes too. `}
                        The site answers all the time. When the test fails, nothing changes. Workers, the scheduler and
                        the terminal of the site change too.
                    </p>
                </>
            )}
            <FormAlert messages={Object.values(errors)} />
            <ActionBar cancel={() => close(false)} busy={busy} focusCancel={refused !== null}>
                <Button
                    onClick={send}
                    disabled={locked || refused !== null}
                    aria-describedby={refused ? why : undefined}
                    data-autofocus={refused ? undefined : ''}
                    loading={busy}
                    loadingText="Starting"
                >
                    {adds ? 'Add' : 'Remove'} {ids.length > 1 ? plural(ids.length, 'extension') : what}
                </Button>
            </ActionBar>
        </div>
    );
}

/** The reason that the change cannot be made: something needs an extension, or the server has none of it. */
function whyNot(
    all: PhpExtensions,
    stays: string | null | undefined,
    lacking: string[],
    server: string,
    version: string,
): ReactNode {
    if (stays) {
        const first = all.list.some((one) => one.called === stays && one.on)
            ? `Remove ${stays} first.`
            : stays === 'composer.json'
              ? 'Take it out of composer.json and deploy. Then it can go.'
              : 'Take that package out of the app and deploy. Then it can go.';
        return (
            <>
                <b className="font-semibold">{stays} needs it.</b> {first}
            </>
        );
    }
    if (lacking.length === 0) return null;
    return (
        <>
            <b className="font-semibold">
                {server} has no {formatChoice(lacking)} for PHP {version}.
            </b>{' '}
            Another PHP version can have it.
        </>
    );
}

/** The steps on the server, and the extensions of the site when they are done. */
function Picture({
    site,
    version,
    server,
    adds,
    has,
    come,
    go,
    neighbours,
}: {
    site: SiteDetail;
    version: string;
    server: string;
    adds: boolean;
    has: PhpExtension[];
    come: PhpExtension[];
    go: string[];
    neighbours: number;
}) {
    // Without a live release there is no page to ask for.
    const answers = site.release_id ? `until ${site.health_path} answers` : 'to see that PHP starts';
    const steps = adds
        ? [
              { name: 'Install', about: 'Off for every site' },
              { name: 'Test', about: `A copy, ${answers}` },
              { name: 'Turn on', about: 'Only here' },
          ]
        : [
              { name: 'Test', about: `A copy without it, ${answers}` },
              { name: 'Turn off', about: 'Only here' },
          ];
    return (
        <div className="overflow-hidden rounded-lg border border-line">
            <p className="flex items-center gap-2 px-3.5 py-2.5 text-fg-2">
                <Icon name="server" size={14} className="text-fg-muted" />
                <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{server}</span>
                <span className="nums text-fg-muted">PHP {version}</span>
            </p>
            <ol
                className="grid border-y border-line-muted px-3.5 py-4 max-sm:gap-4 sm:grid-cols-[repeat(var(--steps),minmax(0,1fr))]"
                style={{ '--steps': steps.length } as React.CSSProperties}
            >
                {steps.map(({ name, about }, index) => {
                    const last = index === steps.length - 1;
                    return (
                        <li
                            key={name}
                            className="relative flex gap-3 sm:flex-col sm:items-center sm:gap-2 sm:px-2 sm:text-center"
                        >
                            {!last && (
                                <span
                                    aria-hidden="true"
                                    className="absolute bg-line-strong max-sm:top-8 max-sm:-bottom-3 max-sm:left-[13px] max-sm:w-px sm:top-[14px] sm:left-[calc(50%+22px)] sm:h-px sm:w-[calc(100%-44px)]"
                                />
                            )}
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'nums grid size-7 shrink-0 place-items-center rounded-full border text-[12.5px] text-fg',
                                    last ? 'border-success-line bg-success-muted' : 'border-line-strong',
                                )}
                            >
                                {index + 1}
                            </span>
                            <span className="min-w-0">
                                <b className="block leading-5 font-semibold text-fg">{name}</b>
                                <span className="block text-[12px] leading-4 text-pretty text-fg-muted">{about}</span>
                            </span>
                        </li>
                    );
                })}
            </ol>
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 bg-success-muted px-3.5 py-3">
                <b className="min-w-0 flex-[1_1_7rem] font-semibold [overflow-wrap:anywhere] text-fg">{site.name}</b>
                <ul className="flex min-w-0 flex-wrap gap-1.5">
                    {has.map((one) => (
                        <Chip key={one.id} gone={go.includes(one.id)}>
                            {one.called}
                        </Chip>
                    ))}
                    {come.map((one) => (
                        <Chip key={one.id} fresh>
                            {one.called}
                        </Chip>
                    ))}
                </ul>
            </div>
            {neighbours > 0 && (
                <p className="border-t border-line-muted px-3.5 py-2.5 text-fg-muted">
                    {neighbours === 1
                        ? 'The other site on this server is not touched.'
                        : `The ${neighbours} other sites on this server are not touched.`}
                </p>
            )}
        </div>
    );
}

function Chip({ fresh = false, gone = false, children }: { fresh?: boolean; gone?: boolean; children: ReactNode }) {
    return (
        <li
            className={cn(
                'inline-flex h-[22px] items-center rounded-full border px-2 font-mono text-[11px]',
                fresh
                    ? 'border-success-fg bg-panel font-semibold text-fg'
                    : gone
                      ? 'border-dashed border-line-strong text-fg-muted line-through'
                      : 'border-success-line text-fg-2',
            )}
        >
            {fresh && (
                <span aria-hidden="true" className="mr-1">
                    +
                </span>
            )}
            {(fresh || gone) && <span className="sr-only">{fresh ? 'New: ' : 'Goes: '}</span>}
            {children}
        </li>
    );
}

/** Xdebug and PCOV end by themselves, so nobody can forget them. */
export function HowLong({
    xdebug = false,
    many = false,
    times = TIMES,
    minutes,
    ends,
    already,
    onChange,
}: {
    /** Shows how much slower it makes a page. */
    xdebug?: boolean;
    /** More than one ends then. */
    many?: boolean;
    times?: typeof TIMES;
    minutes: string;
    ends: string;
    already?: string;
    onChange: (minutes: string) => void;
}) {
    return (
        <div className="flex flex-col gap-3">
            {xdebug && (
                <dl className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1.5 text-[12px] leading-4 text-fg-muted">
                    <dt>A page now</dt>
                    <dd className="contents">
                        <span aria-hidden="true" className="h-2 w-[11%] rounded-full bg-cell-ok" />
                        <span className="nums text-right">1×</span>
                    </dd>
                    <dt>With Xdebug</dt>
                    <dd className="contents">
                        <span aria-hidden="true" className="h-2 rounded-full bg-cell-warn" />
                        <span className="nums text-right text-fg">up to 9×</span>
                    </dd>
                </dl>
            )}
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                <Segmented
                    filter={false}
                    label="For how long"
                    value={minutes}
                    onChange={onChange}
                    options={times.map((time) => ({ value: String(time.minutes), label: time.label }))}
                />
                <p role="status" className="text-[12px] leading-4 text-fg-muted">
                    {many ? 'They turn off by themselves' : 'Turns off by itself'} {formatNear(ends)}
                    {already && ', together with the one that is on'}
                </p>
            </div>
        </div>
    );
}
