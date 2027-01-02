import { router } from '@inertiajs/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Extensions } from '@/components/php/Extensions';
import { MoreSettings } from '@/components/php/More';
import { PhpNumberRow, PhpRow, quietLink } from '@/components/php/Rows';
import { MemoryBar, MemoryPicture, ServerMemory } from '@/components/php/ServerMemory';
import { LimitNews, UsedLegend, UsedWell, UsedWords } from '@/components/php/Used';
import { Segmented } from '@/components/Segmented';
import { StatusPill } from '@/components/Badge';
import { ChangePhp, phpMoves, PhpNews, phpWorks, unknownPhpChange } from '@/components/SitePhp';
import { Skeleton } from '@/components/Skeleton';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { cn } from '@/lib/cn';
import { formatList, formatMonth, plural } from '@/lib/format';
import { canChoose } from '@/lib/phpExtensions';
import {
    FINISH_SECONDS,
    jobMemory,
    maxMemory,
    megabytes,
    phpChanges,
    phpHit,
    phpMost,
    phpNumbers,
    phpReload,
    phpTooSmall,
    phpUse,
    sayPhp,
    sayValue,
    START,
    startWords,
    withPhp,
    type PhpNumber,
    type PhpUse,
} from '@/lib/phpValues';
import type { PhpExtensions, PhpSettings, PhpValues, SiteDetail, SitePhp } from '@/types/models';

/** The PHP of a site: its version, and what its pages may use. */
export function PhpPanel({
    site,
    php,
    values,
    extensions,
    canManage,
    onDirty,
}: {
    site: SiteDetail;
    php: SitePhp;
    /** Null while it loads. */
    values?: PhpValues | null;
    extensions?: PhpExtensions | null;
    canManage: boolean;
    onDirty: (dirty: boolean) => void;
}) {
    const [versions, setVersions] = useState(false);
    const moving = phpMoves(php);
    const unknown = unknownPhpChange(php);
    const locked = phpWorks(php) || unknown;
    const moved = useRef(php.change);
    useEffect(() => {
        const last = moved.current;
        moved.current = php.change;
        if (!last || php.change || last.state === 'failed' || last.state === 'unknown') return;
        notify('success', done(site.name, last, php.version));
    }, [php.change, php.version, site.name]);
    const own = php.choices.find((choice) => choice.version === php.version);
    const ended = php.state === 'ended';
    return (
        <>
            <PhpNews php={php} site={site} canManage={canManage} />
            {values?.problem && canManage && <Banner tone="info">{values.problem}</Banner>}
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                <p className="flex min-w-0 flex-[1_1_320px] items-start gap-2 max-sm:flex-[1_1_9rem] text-[13px] leading-5 text-fg-2">
                    <span className="grid h-5 place-items-center">
                        <StatusMark tone={ended ? 'warn' : 'ok'} />
                    </span>
                    <span>
                        <b className="font-medium text-fg">PHP {php.version}</b>{' '}
                        {ended
                            ? 'gets no security fixes any more. Change to a newer version.'
                            : `gets ${php.state === 'security_only' ? 'security fixes only' : 'fixes'}${own ? `, until ${formatMonth(own.until).replace(' ', '\u00A0')}` : ''}.`}
                        {!ended && !unknown && (
                            <span className="max-sm:hidden">
                                {' '}
                                The web part, workers, scheduler and terminal all run it.
                            </span>
                        )}
                        {php.problem && !values?.problem && canManage && <> {php.problem}</>}
                        {values && <UsedWell values={values} className="max-sm:hidden" />}
                    </span>
                </p>
                {canManage && !php.problem && (
                    <Button
                        variant="default"
                        icon="refresh"
                        className="ml-auto"
                        aria-haspopup="dialog"
                        disabled={locked}
                        onClick={() => setVersions(true)}
                    >
                        Change version
                    </Button>
                )}
                {/* Beside the button it would be five short lines on a phone. */}
                {values && (
                    <UsedWell
                        values={values}
                        className="basis-full pl-[18px] text-[13px] leading-5 text-fg-2 sm:hidden"
                    />
                )}
            </div>
            {values ? (
                <Values
                    site={site}
                    values={values}
                    locked={!canManage || Boolean(values.problem) || locked}
                    moving={phpWorks(php)}
                    onDirty={onDirty}
                >
                    {extensions && (
                        <Extensions
                            site={site}
                            version={php.version}
                            all={extensions}
                            neighbours={values.neighbours}
                            changing={moving ? php.change?.extensions : undefined}
                            locked={!canManage || Boolean(extensions.problem) || locked}
                        />
                    )}
                </Values>
            ) : (
                <Loading />
            )}
            <ChangePhp
                open={versions}
                site={site}
                php={php}
                extensions={extensions?.list.filter((one) => one.on && canChoose(one)).map((one) => one.called)}
                close={() => setVersions(false)}
            />
        </>
    );
}

function done(site: string, { settings, extensions }: NonNullable<SitePhp['change']>, version: string): string {
    if (extensions) {
        const { added, removed, again, longer } = extensions;
        if (again) return `${formatList(again)} ${again.length > 1 ? 'are' : 'is'} back on ${site}`;
        if (longer) return `${formatList(longer)} ${longer.length > 1 ? 'have' : 'has'} more time on ${site}`;
        return added.length > 0 ? `${site} has ${formatList(added)}` : `${formatList(removed)} is off for ${site}`;
    }
    return settings ? `${site} has the new values` : `${site} runs PHP ${version}`;
}

function Loading() {
    return (
        <Card>
            <span role="status" className="sr-only">
                Reading the PHP values…
            </span>
            <CardHeader title="Memory and processes" icon="memory" />
            <div className="flex flex-col gap-6 border-t border-line-muted px-4 pt-3 pb-5">
                <Skeleton className="w-2/3" />
                <Skeleton className="w-1/2" />
                <Skeleton className="w-3/5" />
            </div>
        </Card>
    );
}

function Values({
    site,
    values,
    locked,
    moving,
    onDirty,
    children,
}: {
    site: SiteDetail;
    values: PhpValues;
    locked: boolean;
    moving: boolean;
    onDirty: (dirty: boolean) => void;
    /** Stands between the values and the ones that few apps need. */
    children: ReactNode;
}) {
    const { chosen, usual, limits, before } = values;
    const [draft, setDraft] = useState(chosen);
    const [asks, setAsks] = useState(false);
    const [drags, setDrags] = useState(false);
    const saved = JSON.stringify(chosen);
    // After a failed change the values that somebody wanted are still here. After a good one they are the saved ones.
    useEffect(() => setDraft(chosen), [saved]);
    const changed = phpChanges(values, chosen, draft);
    const dirty = changed.length > 0 && !moving;
    useEffect(() => onDirty(dirty), [dirty]);
    useEffect(() => () => onDirty(false), []);

    const set = <K extends keyof PhpSettings>(key: K, value: PhpSettings[K]) =>
        setDraft((now) => withPhp(now, key, value, usual));
    const use = phpUse(values, draft);
    const picture = use && <MemoryPicture values={values} use={use} />;
    const row = (of: PhpNumber) => {
        const standard = usual[of] ?? 0;
        const known = values.used && (phpMost(values.used, of) || phpHit(values, of));
        return {
            used:
                of === 'processes' && phpHit(values, of)
                    ? (chosen[of] ?? standard)
                    : values.used && phpMost(values.used, of)?.value,
            stopped: of !== 'processes' && phpHit(values, of) !== null,
            happened: known ? <UsedWords of={of} value={draft[of] ?? standard} values={values} /> : undefined,
            about: phpNumbers[of],
            value: draft[of] ?? standard,
            saved: chosen[of] ?? standard,
            usual: standard,
            limits: limits[of],
            onChange: (value: number) => set(of, value),
        };
    };
    const time = row('seconds');
    const withQueue = (words: ReactNode) => (
        <>
            {words}
            {time.value > FINISH_SECONDS &&
                ` A deploy or an update can cut off a request after ${FINISH_SECONDS} seconds, so long work belongs in the queue.`}
        </>
    );
    // A PHP without this limit takes no new one.
    const old = ({ max_memory, ...others }: PhpSettings): PhpSettings =>
        max_memory && (!values.max_memory_since || chosen.max_memory) ? { ...others, max_memory } : others;
    const start = draft.start ?? usual.start;
    const savedStart = chosen.start ?? usual.start;
    const memory = draft.memory ?? usual.memory;
    const hard = maxMemory(memory, limits.max_memory[1]);
    // The number that decides what the site can take is the one that shows whether it fits.
    const byHard = !values.max_memory_since && Boolean(draft.max_memory);
    const fits = use ? Math.floor(use.room / use.processes) : undefined;

    return (
        <>
            <div
                className={cn('flex min-w-0 flex-col gap-3.5', drags && 'php-dragging')}
                onPointerDown={({ target }) => setDrags(target instanceof HTMLElement && target.matches('.php-handle'))}
                onPointerUp={() => setDrags(false)}
                onPointerCancel={() => setDrags(false)}
            >
                <LimitNews
                    site={site}
                    values={values}
                    draft={draft}
                    set={
                        locked
                            ? null
                            : (help) =>
                                  setDraft((now) =>
                                      (Object.keys(help) as (keyof PhpSettings)[]).reduce(
                                          (all, key) => withPhp(all, key, help[key], usual),
                                          now,
                                      ),
                                  )
                    }
                />
                <div className={cn('grid grid-cols-1 gap-3.5', use && 'xl:grid-cols-[minmax(0,1fr)_336px]')}>
                    <fieldset disabled={locked} className="contents xl:flex xl:min-w-0 xl:flex-col xl:gap-3.5">
                        <legend className="sr-only">PHP values of {site.name}</legend>
                        <Card as="section" aria-labelledby="php-use-title" className="max-xl:order-2">
                            <CardHeader
                                id="php-use-title"
                                title="Memory and processes"
                                icon="memory"
                                description={
                                    values.used?.requests ? <UsedLegend used={values.used} /> : 'For its web pages'
                                }
                            />
                            <div className="divide-y divide-line-muted border-t border-line-muted">
                                <PhpNumberRow
                                    {...row('memory')}
                                    fits={byHard ? undefined : fits}
                                    tooMuch={!byHard && use?.tooMuch}
                                    picture={picture}
                                >
                                    What one page may take before PHP stops it.
                                </PhpNumberRow>
                                {values.max_memory_since ? (
                                    <PhpRow
                                        name={hard.name}
                                        ini={hard.ini}
                                        field={
                                            <span className="text-[12.5px] leading-8 text-fg-muted">
                                                {chosen.max_memory && `${sayValue(hard, chosen.max_memory)} `}
                                                {chosen.max_memory ? 'from' : 'From'} PHP {values.max_memory_since}
                                            </span>
                                        }
                                    >
                                        An app can give one of its pages more memory. Older PHP has no limit for that.
                                    </PhpRow>
                                ) : (
                                    <PhpNumberRow
                                        about={hard}
                                        value={draft.max_memory ?? 0}
                                        saved={chosen.max_memory ?? 0}
                                        usual={0}
                                        limits={[Math.max(memory, limits.max_memory[0]), limits.max_memory[1]]}
                                        fits={fits}
                                        tooMuch={byHard && use?.tooMuch}
                                        picture={picture}
                                        onChange={(value) => set('max_memory', value || undefined)}
                                    >
                                        {draft.max_memory
                                            ? draft.max_memory > memory
                                                ? `No page gets more than this. One that asks for even more keeps ${sayPhp('memory', memory)}.`
                                                : 'No page gets more than this, also when the app asks for it.'
                                            : 'An app can give one of its pages more memory, without any limit.'}
                                    </PhpNumberRow>
                                )}
                                {use && (
                                    <PhpNumberRow
                                        {...row('processes')}
                                        fits={Math.floor(use.room / use.memory)}
                                        tooMuch={use.tooMuch}
                                        picture={picture}
                                    >
                                        How many pages it makes at the same time.
                                    </PhpNumberRow>
                                )}
                                {start && savedStart && (
                                    <PhpRow
                                        name={START.name}
                                        ini={START.ini}
                                        custom={start === savedStart && start !== usual.start}
                                        field={
                                            <Segmented
                                                filter={false}
                                                label={START.name}
                                                value={start}
                                                onChange={(value) => set('start', value)}
                                                options={[
                                                    { value: 'ready', label: startWords.ready },
                                                    { value: 'needed', label: startWords.needed },
                                                ]}
                                            />
                                        }
                                        below={
                                            start !== savedStart ? (
                                                <>
                                                    was {startWords[savedStart].toLowerCase()} ·{' '}
                                                    <button
                                                        type="button"
                                                        className={quietLink}
                                                        onClick={() => set('start', savedStart)}
                                                    >
                                                        Undo<span className="sr-only"> {START.name}</span>
                                                    </button>
                                                </>
                                            ) : null
                                        }
                                    >
                                        {start === 'ready'
                                            ? 'They wait for visitors, so each page starts at once.'
                                            : 'They take no memory while nobody visits. The first visitor then waits a little.'}
                                    </PhpRow>
                                )}
                            </div>
                        </Card>
                        <Card as="section" aria-labelledby="php-request-title" className="max-xl:order-3">
                            <CardHeader id="php-request-title" title="What one request may do" icon="site" />
                            <div className="divide-y divide-line-muted border-t border-line-muted">
                                <PhpNumberRow {...row('upload')}>
                                    For one file. The web server lets the same size through.
                                </PhpNumberRow>
                                <PhpNumberRow {...time} happened={time.happened && withQueue(time.happened)}>
                                    {withQueue('Only the work of PHP counts, not waiting for the database.')}
                                </PhpNumberRow>
                                <PhpNumberRow {...row('fields')}>
                                    PHP drops what is above it, and the visitor sees no error.
                                </PhpNumberRow>
                            </div>
                        </Card>
                        <Card as="section" aria-labelledby="php-jobs-title" className="max-xl:order-4">
                            <CardHeader
                                id="php-jobs-title"
                                title="Background work"
                                icon="worker"
                                description="For its workers and scheduler"
                            />
                            <div className="divide-y divide-line-muted border-t border-line-muted">
                                <PhpNumberRow
                                    about={jobMemory}
                                    value={draft.job_memory ?? 0}
                                    saved={chosen.job_memory ?? 0}
                                    usual={0}
                                    limits={limits.job_memory}
                                    onChange={(value) => set('job_memory', value || undefined)}
                                >
                                    {draft.job_memory
                                        ? 'A job or scheduled command that needs more is stopped.'
                                        : 'A job or scheduled command may take as much as it needs.'}
                                </PhpNumberRow>
                            </div>
                        </Card>
                    </fieldset>
                    {use && <ServerMemory site={site} values={values} use={use} className="max-xl:order-1" />}
                </div>
                {children}
                <MoreSettings values={values} draft={draft} locked={locked} change={setDraft} />

                {!dirty && !locked && (before || Object.keys(chosen).length > 0) && (
                    <div className="flex flex-wrap items-center justify-end gap-x-4 gap-y-2 text-[12px] leading-5 text-fg-muted">
                        {before && (
                            <p className="mr-auto min-w-0 [overflow-wrap:anywhere]">
                                {before.actor} changed the values
                                {before.at && (
                                    <>
                                        {' '}
                                        <Time at={before.at} />
                                    </>
                                )}
                                .{' '}
                                <button
                                    type="button"
                                    className={quietLink}
                                    onClick={() => setDraft(old(before.settings))}
                                >
                                    Bring back the old ones
                                </button>
                            </p>
                        )}
                        {Object.keys(chosen).length > 0 && (
                            <Button size="sm" variant="default" onClick={() => setDraft({})}>
                                All back to default
                            </Button>
                        )}
                    </div>
                )}
                {dirty && !locked && (
                    <SaveBar
                        site={site}
                        count={changed.length}
                        values={values}
                        use={use}
                        discard={() => setDraft(chosen)}
                        setProcesses={(count) => set('processes', count)}
                        review={() => setAsks(true)}
                    />
                )}
            </div>
            <Review open={asks} site={site} values={values} draft={draft} close={() => setAsks(false)} />
        </>
    );
}

function SaveBar({
    site,
    count,
    values,
    use,
    discard,
    setProcesses,
    review,
}: {
    site: SiteDetail;
    count: number;
    values: PhpValues;
    use: PhpUse | null;
    discard: () => void;
    setProcesses: (count: number) => void;
    review: () => void;
}) {
    const fewer = use ? Math.floor(use.room / use.memory) : 0;
    return (
        <div
            role="region"
            aria-label="Values that are not saved"
            className="php-save sticky [@media(max-height:240px)]:static bottom-[calc(var(--tabs-height)+8px)] z-20 flex flex-wrap items-center gap-x-4 gap-y-2.5 rounded-lg border border-line-strong bg-overlay px-4 py-3 shadow-popover lg:bottom-4"
        >
            <p className="flex min-w-0 flex-[1_1_180px] max-sm:flex-[1_1_7rem] items-start gap-2 text-[12.5px] leading-[18px] text-fg-2">
                <span className="grid h-[18px] place-items-center">
                    <StatusMark tone={use?.tooMuch ? 'warn' : 'neutral'} />
                </span>
                <span>
                    {use?.tooMuch ? (
                        <>
                            <b className="font-semibold text-fg">
                                {megabytes(-use.free)} too much for {site.server_name}.
                            </b>{' '}
                            {fewer > 0 && (
                                <span className="[@media(max-height:480px)]:hidden">
                                    With {megabytes(use.memory)} each, {plural(fewer, 'process', 'processes')} fit.
                                </span>
                            )}
                        </>
                    ) : (
                        <b className="font-semibold text-fg">{plural(count, 'value')} not saved</b>
                    )}
                </span>
            </p>
            {/* Below this width the picture is not beside the values. */}
            {use && (
                <MemoryBar
                    values={values}
                    use={use}
                    className="order-first h-2.5 w-full max-sm:hidden xl:hidden [@media(max-height:480px)]:hidden"
                />
            )}
            <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
                <Button variant="invisible" onClick={discard}>
                    Discard
                </Button>
                {use?.tooMuch && fewer > 0 && (
                    <Button variant="default" onClick={() => setProcesses(fewer)}>
                        <span className="max-sm:hidden">Use </span>
                        {plural(fewer, 'process', 'processes')}
                    </Button>
                )}
                <Button onClick={review}>Review and save</Button>
            </div>
        </div>
    );
}

interface NewValues {
    site: SiteDetail;
    values: PhpValues;
    draft: PhpSettings;
}

/** Only jobs get these values. Web pages do not, so there is nothing to try. */
function onlyForJobs({ values, draft }: NewValues): boolean {
    const changed = phpChanges(values, values.chosen, draft);
    return changed.length === 1 && changed[0]!.key === 'job_memory';
}

function Review({ open, close, ...about }: NewValues & { open: boolean; close: () => void }) {
    const { shown, round, opened, ...dialog } = useOpening(open && about, close);
    const { site } = shown ?? about;
    const onlyJobs = shown !== null && onlyForJobs(shown);
    return (
        <Dialog
            open={dialog.open}
            onClose={opened.close}
            locked={opened.busy}
            size="lg"
            title={onlyJobs ? `Give ${site.name} this value?` : `Give ${site.name} these values?`}
            description={
                onlyJobs
                    ? 'Only its workers and scheduler get it. Web pages do not notice.'
                    : `Sokmo checks them beside the running site first. Visitors get them only when ${site.health_path} answers. Otherwise nothing changes.`
            }
        >
            {shown && <ReviewForm key={round} {...shown} {...opened} />}
        </Dialog>
    );
}

function ReviewForm({ site, values, draft, busy, setBusy, close }: NewValues & Opened) {
    const { chosen, neighbours } = values;
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [now, next] = [phpUse(values, chosen), phpUse(values, draft)];
    const changed = phpChanges(values, chosen, draft);
    const onlyJobs = onlyForJobs({ site, values, draft });
    const cell = 'min-w-0 px-3 max-sm:px-2 py-2 [overflow-wrap:anywhere]';

    function save() {
        router.put(
            `/sites/${site.id}/php-settings`,
            { ...draft },
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setErrors({});
                },
                onSuccess: close,
                onError: setErrors,
                onFinish: () => setBusy(false),
            },
        );
    }

    return (
        <div className="flex flex-col gap-4 text-[12.5px]">
            <div className="grid grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)_minmax(0,1.1fr)] max-sm:grid-cols-[minmax(0,1fr)_minmax(0,0.9fr)_minmax(0,1.25fr)]">
                <span />
                <span className={cn(cell, 'rounded-t-md border border-b-0 border-success-line bg-success-muted')}>
                    <Column title="Now" tone="ok" chip="In use" />
                </span>
                <span className={cn(cell, 'ml-2 rounded-t-md border border-b-0 border-dashed border-line-strong')}>
                    <Column title="New" tone="info" chip={onlyJobs ? 'For new jobs' : 'Checked first'} />
                </span>
                {changed.map(({ key, name, was, now: wanted }, index) => {
                    const last = index === changed.length - 1 && !(now && next && now.most !== next.most);
                    return (
                        <div key={key} className="contents">
                            <span className="border-t border-line-muted py-2 pr-2 text-fg-2">{name}</span>
                            <span
                                className={cn(
                                    cell,
                                    'nums border-x border-t border-success-line bg-success-muted text-fg-2',
                                    last && 'rounded-b-md border-b',
                                )}
                            >
                                {was}
                            </span>
                            <b
                                className={cn(
                                    cell,
                                    'nums ml-2 border-x border-t border-x-line-strong border-t-line-muted font-semibold text-fg [border-inline-style:dashed]',
                                    last && 'rounded-b-md border-b border-b-line-strong [border-bottom-style:dashed]',
                                )}
                            >
                                {wanted}
                            </b>
                        </div>
                    );
                })}
                {now && next && now.most !== next.most && (
                    <>
                        <span className="border-t border-line-muted py-2 pr-2 text-fg-2">At most, together</span>
                        <span
                            className={cn(
                                cell,
                                'flex flex-col gap-1.5 rounded-b-md border border-success-line bg-success-muted',
                            )}
                        >
                            <span className="nums text-fg-2">{megabytes(now.most)}</span>
                            <MemoryBar values={values} use={now} className="h-3" />
                        </span>
                        <span
                            className={cn(
                                cell,
                                'ml-2 flex flex-col gap-1.5 rounded-b-md border border-line-strong border-t-line-muted [border-bottom-style:dashed] [border-inline-style:dashed]',
                            )}
                        >
                            <span className="nums font-semibold text-fg">{megabytes(next.most)}</span>
                            <MemoryBar values={values} use={next} className="h-3" />
                        </span>
                    </>
                )}
            </div>
            {next?.tooMuch && (
                <Banner tone="warning" title={`${megabytes(-next.free)} too much for ${site.server_name}`}>
                    When all {next.processes} processes are full, the server stops some of them
                    {neighbours > 0 && ', also those of your other sites'}.
                </Banner>
            )}
            <WhatChanges values={values} draft={draft} onlyJobs={onlyJobs} />
            <FormAlert messages={Object.values(errors)} />
            <ActionBar cancel={close} busy={busy}>
                <Button onClick={save} data-autofocus loading={busy} loadingText="Starting">
                    {onlyJobs ? 'Save' : 'Check and save'}
                </Button>
            </ActionBar>
        </div>
    );
}

/** What the new values mean for visitors, jobs and deploys. */
function WhatChanges({ values, draft, onlyJobs }: Omit<NewValues, 'site'> & { onlyJobs: boolean }) {
    const { chosen, commands } = values;
    const changed = phpChanges(values, chosen, draft);
    const normal = draft.memory ?? values.usual.memory;
    const small = changed.some(({ key }) => key === 'memory' || key === 'max_memory') && phpTooSmall(values, draft);
    const jobs = changed.some(({ key }) => key === 'job_memory');
    return (
        <ul className="flex list-disc flex-col gap-1 pl-4 leading-relaxed text-fg-2 marker:text-fg-subtle">
            {draft.block_commands && !chosen.block_commands && (
                <li>
                    Web pages lose {commands.join(', ')}. A page that needs one of them shows an error. Workers, the
                    scheduler and the terminal keep them.
                </li>
            )}
            {small && (
                <li>
                    The largest page of the last days took {sayPhp('memory', Math.ceil(small))}. It would get an error.
                </li>
            )}
            {draft.max_memory && draft.max_memory !== chosen.max_memory && (
                <li>
                    No page gets more than {sayPhp('memory', draft.max_memory)}. One that asks for more{' '}
                    {draft.max_memory > normal ? `keeps ${sayPhp('memory', normal)}, and ` : ''}can get an error.
                </li>
            )}
            {jobs && draft.job_memory && (
                <>
                    <li>
                        A job or scheduled command that needs more than {sayValue(jobMemory, draft.job_memory)} is
                        stopped. The next job starts 2 seconds later.
                    </li>
                    <li>
                        Laravel runs the stopped job again, or counts it as failed, after 90 seconds or the{' '}
                        <code>retry_after</code> of the app.
                    </li>
                </>
            )}
            {jobs && <li>The workers finish their jobs, then start again. Deploys wait for that.</li>}
            {!onlyJobs && (
                <li>
                    {phpReload}
                    {!jobs && ' Deploys wait until it is done, a few seconds.'}
                </li>
            )}
            <li>The old values stay one press away on this page, and in the Diary.</li>
        </ul>
    );
}

function Column({ title, tone, chip }: { title: string; tone: 'ok' | 'info'; chip: string }) {
    return (
        <span className="flex flex-wrap items-center justify-between gap-x-2">
            <b className="text-[13px] font-semibold text-fg">{title}</b>
            <StatusPill tone={tone} className="bg-transparent! px-0!">
                {chip}
            </StatusPill>
        </span>
    );
}
