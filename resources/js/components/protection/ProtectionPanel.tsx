import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { OneForAll } from '@/components/arrival/Pictures';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { Bell, Shield } from '@/components/icons';
import { Skeleton } from '@/components/Skeleton';
import { useNow } from '@/hooks/useNow';
import { useProtectionSave, useSeen, type ProtectionSave } from '@/hooks/useProtection';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatDate, plural } from '@/lib/format';
import {
    checks,
    countOf,
    countsFrom,
    MAYBE_COUNTED,
    maybeCounted,
    HELD,
    OFF_WAITS,
    onlyWatches,
    scannerChecks,
    signInWorks,
    sumSince,
    UNKNOWN_COUNTED,
    watchDay,
    watchFound,
    type Sums,
} from '@/lib/protection';
import { siteTabHref } from '@/lib/siteParts';
import { checkFails } from '@/lib/uploads';
import type { ProtectionLimit, ProtectionMode, ProtectionSeen, SiteDetail, SiteProtection } from '@/types/models';

import { FarMore } from './Alert';
import { Allowed } from './Allowed';
import { Checks } from './Checks';
import { AllowDialog, RaiseDialog, type AskedAllow } from './Dialogs';
import { Flow } from './Flow';
import { Modes } from './Modes';
import { Question, QuestionLoading, StillCounts } from './Question';
import { Refused, type StoppedRow } from './Refused';
import { RefusedFiles, type LookedAt } from './RefusedFiles';
import { Uploads } from './Uploads';

/** The Protection tab of a site: the picture, the choice, what was stopped, and the limits. */
export function ProtectionPanel({
    site,
    protection,
    canManage,
}: {
    site: SiteDetail;
    /** Undefined while it loads, null when it is off and the server's agent does not know it. */
    protection?: SiteProtection | null;
    canManage: boolean;
}) {
    if (protection === undefined) return <Loading />;
    if (protection === null)
        return (
            <Card className="px-4 py-3.5 text-[12.5px] leading-[18px] text-fg-2">
                This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.
            </Card>
        );
    if (protection.needs_agent)
        return <Lacking site={site} mode={protection.mode} lacks={protection.needs_agent} canManage={canManage} />;
    return <Loaded site={site} protection={protection} canManage={canManage} />;
}

/** Somebody chose a mode, and the server cannot do it yet. Off is the way out. */
function Lacking({
    site,
    mode,
    lacks,
    canManage,
}: {
    site: SiteDetail;
    mode: ProtectionMode;
    lacks: string;
    canManage: boolean;
}) {
    const save = useProtectionSave(site.id);
    return (
        <>
            <Card className="px-4 py-3.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">{lacks}</Card>
            <div className="flex flex-col gap-3.5">
                <Modes
                    mode={mode}
                    saving={save.pending?.change?.mode}
                    locked={!canManage}
                    onlyOff
                    suggest={false}
                    onChoose={(next) => save.put('modes', { mode: next })}
                />
                <FormAlert messages={save.refusedAt('modes')} />
            </div>
        </>
    );
}

function Loading() {
    return (
        <Card>
            <span role="status" className="sr-only">
                Reading the protection
            </span>
            <div className="flex h-[226px] flex-col justify-center gap-6 px-4">
                <Skeleton className="w-2/3" />
                <Skeleton className="w-1/2" />
                <Skeleton className="w-3/5" />
            </div>
        </Card>
    );
}

/** Rows with something in them, the most first. What the server just counted is newer than the page. */
function rowsOf(sums: Sums, seen: ProtectionSeen | undefined, same: boolean): StoppedRow[] {
    return checks
        .map((check) => {
            const line = seen?.lines.find((one) => one.check === check);
            const files = check === 'uploads' ? seen?.files : undefined;
            return { check, line, files, count: Math.max(sums[check], same ? (line?.count ?? 0) : 0) };
        })
        .filter(({ count }) => count > 0)
        .sort((a, b) => b.count - a.count);
}

function Loaded({ site, protection, canManage }: { site: SiteDetail; protection: SiteProtection; canManage: boolean }) {
    const { mode, watch, alert, limits, allowed, hours } = protection;
    const now = useNow(60_000);
    const save = useProtectionSave(site.id);
    const [asked, setAsked] = useState<AskedAllow>();
    const [raise, setRaise] = useState<ProtectionLimit>();
    const [looked, setLooked] = useState<LookedAt>();
    /** The answer whose question somebody has settled with "No". The server is asked again at once. */
    const [settled, setSettled] = useState<ProtectionSeen>();
    const server = useSeen(
        site.id,
        canManage && mode !== 'off',
        [
            mode,
            protection.since,
            limits.sign_in.per_minute,
            limits.site.per_minute,
            allowed.length,
            settled?.asked_at,
        ].join(),
    );
    const { seen } = server;

    const from = countsFrom(protection, now);
    const counted = sumSince(hours, from);
    const sums = { ...counted, unknown: counted.unknown || seen?.unknown === true };
    // On from today: the server counts from midnight, so also what Watch only counted.
    const same = mode === 'watch' || new Date(protection.since).getTime() <= new Date(now).setHours(0, 0, 0, 0);
    const rows = rowsOf(sums, seen, same);
    const watching = onlyWatches(protection);
    // Requests, as the picture draws them. The app gets the request of a refused file.
    const stopped = rows
        .filter(({ check }) => check !== 'uploads' && !(watching && check === 'sign_in'))
        .reduce((sum, { count }) => sum + count, 0);
    // While that limit is off, there is nothing to answer: the answer would start it.
    const works = !watching || signInWorks(protection);
    const question = (works && seen !== settled && seen?.question) || null;
    const over = watch?.over === true;
    const mayAsk = (over || (watching && works)) && sums.sign_in + sums.site > 0;
    const missing = limits.needs === 'real_address' && limits.on && mode !== 'off';
    const since = watch ? `since ${formatDate(watch.started_at)}` : 'today';

    const picture = (
        <Flow
            site={site}
            mode={mode}
            through={hours.length > 0 ? sums.through : undefined}
            stopped={(mode === 'on' || hours.length > 0) && !(sums.unknown && stopped === 0) ? stopped : undefined}
        />
    );
    const modes = (
        <div className="flex flex-col gap-3.5">
            <Modes
                mode={mode}
                saving={save.pending?.place === 'modes' ? save.pending.change?.mode : undefined}
                locked={!canManage || (save.busy && save.pending?.place !== 'modes')}
                suggest={mode === 'off'}
                onChoose={(next) => save.put('modes', { mode: next })}
            />
            <FormAlert messages={save.refusedAt('modes')} />
        </div>
    );

    const held = protection.held && <Held save={save} canManage={canManage} />;

    if (mode === 'off')
        return (
            <>
                {held || (
                    <Card as="section" aria-labelledby="protection-title">
                        {protection.off_waits ? (
                            <div className="pb-3.5">
                                <Title>{OFF_WAITS}</Title>
                            </div>
                        ) : (
                            <>
                                <Title>
                                    {site.runtime === 'php'
                                        ? 'Refuses scanners, visitors who send far too many requests, and scripts in uploaded files.'
                                        : 'Refuses scanners and visitors who send far too many requests.'}
                                </Title>
                                {picture}
                            </>
                        )}
                    </Card>
                )}
                {modes}
                <p className="px-0.5 text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                    Protection does not repair a weakness in your app. Keep your packages up to date.
                </p>
            </>
        );

    const said = (line: StoppedRow['line']) =>
        line &&
        `${countOf(line.check, line.count)} ${watch ? `since ${formatDate(watch.started_at)}` : 'today'}, from ${plural(line.address_count, 'address', 'addresses')}.`;
    const alertLine = seen?.lines.find((line) => line.check === alert?.check);
    const listed = question ? rows.filter((row) => row.check !== question.check) : rows;
    const onlyScanners = question !== null && listed.every(({ check }) => (scannerChecks as string[]).includes(check));
    const refusedFiles = rows.find(({ check }) => check === 'uploads');
    const look = ({ files = [], count }: StoppedRow) => setLooked({ files, count, at: 0 });
    const when = over && watch ? `in ${plural(watchDay(watch, now).days, 'day')}` : since;
    const uncounted = hours.length === 0 && !protection.counted_at;
    const uploads = (
        <Uploads
            site={site}
            protection={protection}
            files={sums.files}
            refused={refusedFiles?.count ?? 0}
            when={when}
            empty={uncounted ? 'No files are counted yet.' : watch ? 'No files so far.' : 'No files were sent today.'}
        />
    );
    const list = (
        <Refused
            title={onlyScanners ? 'Scanners' : watch ? 'Would be refused' : 'Refused'}
            when={when}
            empty={
                sums.unknown
                    ? UNKNOWN_COUNTED
                    : uncounted
                      ? NOT_COUNTED
                      : watch
                        ? 'Nobody so far.'
                        : 'Nobody was refused today.'
            }
            rows={listed}
            protection={protection}
            aside={
                [maybeCounted(hours, from) && MAYBE_COUNTED, sums.unknown && listed.length > 0 && UNKNOWN_COUNTED]
                    .filter(Boolean)
                    .join(' ') || undefined
            }
            seen={{ silent: server.silent, cut: seen?.cut ?? false, asking: server.asking, again: server.again }}
            canManage={canManage}
            className="flex-1"
            onLook={look}
            onAllow={(line) =>
                line.allow &&
                setAsked({
                    allow: line.allow,
                    counted: said(line),
                    addressCount: line.address_count,
                    still: line.still?.[0],
                })
            }
        />
    );
    const asks =
        question && seen && canManage ? (
            <Question
                question={question}
                seen={seen}
                save={save}
                onKept={() => setSettled(seen)}
                onAllow={() =>
                    setAsked({
                        allow: { what: 'address', check: question.check, addresses: [question.address] },
                        counted: `${countOf(question.check, question.count)} since ${formatDate(seen.since)}.`,
                    })
                }
            />
        ) : mayAsk && server.waiting ? (
            <QuestionLoading />
        ) : (
            watching && works && canManage && !question && <StillCounts save={save} />
        );
    const side = (
        <div className="flex min-w-0 flex-col gap-3.5">
            <Checks site={site} protection={protection} save={save} canManage={canManage} className="flex-1" />
            {allowed.length > 0 && <Allowed allowed={allowed} save={save} canManage={canManage} />}
            {watch && !over && <Next at={watch.ends_at} />}
        </div>
    );
    const main = (children: ReactNode) => (
        <div className="grid gap-3.5 xl:grid-cols-[minmax(0,1fr)_336px]">
            <div className="flex min-w-0 flex-col gap-3.5">{children}</div>
            {side}
        </div>
    );
    const apart = missing && <NotApart site={site} protection={protection} canManage={canManage} quiet={over} />;

    return (
        <>
            {held}
            {alert && !over && (
                <FarMore
                    alert={alert}
                    now={now}
                    seen={seen}
                    waiting={server.waiting}
                    opens={protection.uploads.on && protection.uploads.open.on}
                    line={alertLine}
                    save={canManage ? save : undefined}
                    onRaise={() => alert.check !== 'uploads' && setRaise(alert.check)}
                    onLook={refusedFiles?.files?.length ? () => look(refusedFiles) : undefined}
                    onAllow={() =>
                        alertLine?.allow &&
                        setAsked({
                            allow: alertLine.allow,
                            counted: said(alertLine),
                            addressCount: alertLine.address_count,
                        })
                    }
                />
            )}
            {over ? (
                <>
                    <Card as="section" aria-labelledby="protection-title">
                        <Title>
                            {watchFound({
                                ...sums,
                                ...Object.fromEntries(rows.map((r) => [r.check, r.count])),
                                stopped,
                            })}
                        </Title>
                        {picture}
                        {canManage && <OverActions save={save} question={question?.check ?? null} />}
                    </Card>
                    {apart}
                    {main(
                        <>
                            {asks}
                            {uploads}
                            {list}
                        </>,
                    )}
                </>
            ) : (
                <>
                    {apart}
                    {main(
                        <>
                            {!missing && (
                                <Card as="section" aria-labelledby="protection-title">
                                    <Title beside={watch ? <WatchDays watch={watch} now={now} /> : 'today'}>
                                        {titleOf(
                                            site,
                                            protection,
                                            { ...sums, stopped, uploads: refusedFiles?.count ?? 0 },
                                            watching && works,
                                        )}
                                    </Title>
                                    {picture}
                                </Card>
                            )}
                            {modes}
                            {asks}
                            {uploads}
                            {list}
                        </>,
                    )}
                </>
            )}
            {canManage && over && <OverBar save={save} />}
            <RefusedFiles
                site={site}
                protection={protection}
                looked={looked}
                onTurn={(at) => setLooked((now) => now && { ...now, at })}
                onAllow={
                    canManage
                        ? (allow) => {
                              setLooked(undefined);
                              setAsked({ allow });
                          }
                        : undefined
                }
                onClose={() => setLooked(undefined)}
            />
            <AllowDialog
                site={site}
                protection={protection}
                asked={asked}
                save={save}
                onClose={() => setAsked(undefined)}
            />
            <RaiseDialog
                check={raise}
                protection={protection}
                seen={seen}
                save={save}
                onClose={() => setRaise(undefined)}
            />
        </>
    );
}

/** After a restore of the panel. Any other change sends all settings too. */
function Held({ save, canManage }: { save: ProtectionSave; canManage: boolean }) {
    return (
        <Card as="section" aria-labelledby="protection-held">
            <div className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                <div className="flex min-w-0 flex-1 flex-col gap-1">
                    <h2
                        id="protection-held"
                        className="text-[14px] leading-5 font-medium tracking-[-0.005em] text-pretty"
                    >
                        {HELD}
                    </h2>
                    <p className="max-w-[560px] text-[12.5px] leading-[18px] text-pretty text-fg-2">
                        Sokmo went back to an older copy of itself. Until you send these settings or change one, the
                        server keeps what it has.
                    </p>
                </div>
                {canManage && (
                    <Button
                        variant="primary"
                        className="max-sm:h-11 max-sm:w-full"
                        loading={save.pending?.place === 'held'}
                        loadingText="Sending"
                        disabled={save.busy}
                        onClick={() => save.put('held', {})}
                    >
                        Send these settings
                    </Button>
                )}
            </div>
            <FormAlert className="px-4 pb-3.5" messages={save.refusedAt('held')} />
        </Card>
    );
}

const NOT_COUNTED = 'Nothing is counted yet. The numbers come every 5 minutes.';

/** One sentence that says how it is. It only says what the server has already. */
function titleOf(
    site: SiteDetail,
    protection: SiteProtection,
    { stopped, uploads, files, unknown }: Sums,
    watching: boolean,
): string {
    const { mode, alert } = protection;
    if (site.setup_status === 'failed') return 'The server does not have your last change yet.';
    if (site.setup_waiting || (site.setup_status && site.setup_status !== 'ok'))
        return 'Your change is on its way to the server.';
    if (mode === 'watch') return 'Sokmo only counts. Nobody is refused.';
    if (alert) return site.status === 'up' ? 'The site works as usual.' : 'What came to the site.';
    if (watching) return 'It is on. One question is still open.';
    if (checkFails(protection)) return 'It is on. Uploaded files are not checked now.';
    if (files.unchecked > 0) return 'It is on. Some files were not checked.';
    const day = stopped + uploads > 0 || unknown ? 'A normal day.' : 'A quiet day.';
    return protection.held ? day : `${day} Nothing needs you.`;
}

function Title({ children, beside }: { children: ReactNode; beside?: ReactNode }) {
    return (
        <div className="flex items-start gap-4 px-4 pt-3.5">
            <h2
                id="protection-title"
                className="min-w-0 flex-1 text-[14px] leading-5 font-medium tracking-[-0.005em] text-pretty"
            >
                {children}
            </h2>
            {beside && <div className="shrink-0 text-[12px] leading-5 text-fg-muted">{beside}</div>}
        </div>
    );
}

function WatchDays({ watch, now }: { watch: NonNullable<SiteProtection['watch']>; now: number }) {
    const { day, days } = watchDay(watch, now);
    return (
        <span className="flex h-5 items-center gap-2.5">
            <span className="max-sm:sr-only">
                Day {day} of {days}
            </span>
            <span aria-hidden="true" className="flex gap-[3px]">
                {Array.from({ length: days }, (_, at) => (
                    <i
                        key={at}
                        className={cn(
                            'h-1.5 w-4 rounded-[3px] max-[359px]:w-3',
                            at < day ? 'bg-accent-fg' : 'bg-line',
                            at === day - 1 && 'opacity-55',
                        )}
                    />
                ))}
            </span>
        </span>
    );
}

function Next({ at }: { at: string }) {
    return (
        <Card className="flex items-center gap-3 px-4 py-3">
            <span className="grid size-[34px] shrink-0 place-items-center rounded-lg border border-line-strong bg-raised text-fg-2">
                <Bell size={18} aria-hidden="true" />
            </span>
            <div className="min-w-0">
                <p className="text-[13px] leading-5 font-medium">Next: {formatDate(at)}</p>
                <p className="text-[12px] leading-4 text-fg-muted">Sokmo tells you what it found.</p>
            </div>
        </Card>
    );
}

/** The two ways on after Watch. */
function OverButtons({ save }: { save: ProtectionSave }) {
    const next = save.pending?.place === 'watch' ? save.pending.change?.mode : undefined;
    return (
        <>
            <Button
                variant="default"
                loading={next === 'watch'}
                loadingText="Saving"
                disabled={save.busy && next !== 'watch'}
                onClick={() => save.put('watch', { mode: 'watch' })}
            >
                Watch longer
            </Button>
            <Button
                loading={next === 'on'}
                loadingText="Turning on"
                disabled={save.busy && next !== 'on'}
                onClick={() => save.put('watch', { mode: 'on' })}
            >
                Turn on
            </Button>
        </>
    );
}

function OverActions({ save, question }: { save: ProtectionSave; question: ProtectionLimit | null }) {
    if (!useRoomy()) return null;
    return (
        <div className="flex flex-col gap-3 border-t border-line-muted px-4 py-3">
            <div className="flex items-center justify-between gap-4">
                <p className="min-w-0 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                    {question
                        ? 'You can turn it on now and answer the question below later.'
                        : 'Until you turn it on, it goes on counting and refuses nobody.'}
                </p>
                <div className="flex shrink-0 gap-2">
                    <OverButtons save={save} />
                </div>
            </div>
            <FormAlert messages={save.refusedAt('watch')} />
        </div>
    );
}

/** On a phone they stay at the bottom of the screen, and so does what the server says to them. */
function OverBar({ save }: { save: ProtectionSave }) {
    if (useRoomy()) return null;
    return (
        <ActionBar sticky className="-mx-3.5 w-auto! flex-wrap! [&>button]:h-11! [&>button]:flex-[1_1_0]!">
            <FormAlert className="shrink-0 basis-full" messages={save.refusedAt('watch')} />
            <OverButtons save={save} />
        </ActionBar>
    );
}

/** All visitors come with one address, so a limit would refuse all of them. */
function NotApart({
    site,
    protection,
    canManage,
    quiet,
}: {
    site: SiteDetail;
    protection: SiteProtection;
    canManage: boolean;
    /** Another button of the page comes first. */
    quiet: boolean;
}) {
    const cloudflare = protection.limits.behind === 'cloudflare';
    return (
        <Card as="section" aria-labelledby="protection-apart">
            <h2
                id="protection-apart"
                className="px-4 pt-3.5 text-[14px] leading-5 font-medium tracking-[-0.005em] text-pretty"
            >
                Sokmo cannot tell your visitors apart yet.
            </h2>
            <OneForAll
                seen={cloudflare ? 'cloudflare' : 'other'}
                site={site}
                end={{
                    mark: <Shield size={24} />,
                    name: 'Check',
                    className: 'border-accent-line! bg-accent-muted! text-accent-fg',
                }}
            />
            <div className="flex flex-col gap-3 border-t border-line-muted px-4 py-3 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                <p className="max-w-[480px] min-w-0 flex-1 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                    All visits arrive from the address of {cloudflare ? 'Cloudflare' : 'a proxy'}, so a limit would
                    refuse everybody. {cloudflare ? 'Cloudflare' : 'The proxy'} can send the real address along.
                </p>
                {canManage && (
                    <Button
                        href={siteTabHref(site.id, 'settings')}
                        variant={quiet ? 'default' : 'primary'}
                        className="max-sm:h-11 max-sm:w-full"
                    >
                        {cloudflare ? 'Set up Cloudflare' : 'Set up the proxy'}
                    </Button>
                )}
            </div>
        </Card>
    );
}
