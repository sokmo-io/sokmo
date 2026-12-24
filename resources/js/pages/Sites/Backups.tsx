import { Link, router, useForm } from '@inertiajs/react';
import { useEffect, useMemo, useState, type ReactNode } from 'react';

import { notCovered, PlanDialog, planWords, suggested, suggestedWhy, type PlannedSite } from '@/components/BackupPlan';
import {
    AgentNotice,
    BackupList,
    KeyCard,
    KeyNotice,
    backupActive,
    canRestore,
    useBackupDialogs,
} from '@/components/Backups';
import { Banner } from '@/components/Banner';
import { NightMark } from '@/components/backups/NightMark';
import { NightStrip } from '@/components/backups/NightStrip';
import { RestoreTest } from '@/components/backups/RestoreTest';
import { BackupWay, FirstWay } from '@/components/backups/Way';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { TableToggle } from '@/components/charts/ChartTable';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { FormAlert } from '@/components/FormAlert';
import { FoldedCard } from '@/components/Phone';
import { olderWords, RestoreCard, restoreMoving, restoreOpen } from '@/components/Restore';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useRoomy } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { enoughNights, lastNight, nightNote, nightsWithout, nightWords } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { NO_BACKUPS } from '@/lib/databaseChoice';
import { formatBytes, plural } from '@/lib/format';
import { canMove } from '@/lib/motion';
import { toneText } from '@/lib/status';
import type { Backup, BackupKey, NightState } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

/** Without a database there are no backups, and somebody can take it away while this page is open. */
const reload = ['backups', 'database_choice'];

/** Brings the list of copies into view, and reading goes on there. */
function showCopies() {
    const title = document.getElementById('site-backups-title');
    if (!title) return;
    title.tabIndex = -1;
    title.style.outline = 'none';
    title.focus({ preventScroll: true });
    title.closest('section')?.scrollIntoView?.({ block: 'start', behavior: canMove() ? 'smooth' : 'auto' });
}

/** For a database in a file, which no backup can be made of. */
export function NoBackups() {
    return (
        <EmptyState art="storage" title={NO_BACKUPS}>
            It cannot restore it either. Make your own copies of shared/database.sqlite until then.
        </EmptyState>
    );
}

export function BackupsPanel({
    siteId,
    siteName,
    hasDatabase = true,
    ready,
    backups,
}: {
    siteId: string;
    siteName: string;
    /** Whether the site has a database to back up. With one, no backups yet means that they are on their way. */
    hasDatabase?: boolean;
    /** The site is set up, so it has a database. */
    ready: boolean;
    backups?: SiteBackups | null;
}) {
    // The visit that opens this tab brings them. The browser's Back shows the page as it was, which can be old.
    useEffect(
        () =>
            router.on('navigate', ({ detail }) => {
                if (detail.type === 'history') router.reload({ only: reload });
            }),
        [],
    );
    const active = backups?.rows.some(backupActive) ?? false;
    const testing = backups?.tests.running ?? null;
    const working = active || restoreMoving(backups?.restore ?? null) || testing?.waiting === false;
    // A test can wait for hours until the server is free.
    useLivePoll(working || testing !== null, working ? 3000 : 10000, reload, 'pause');

    if (!hasDatabase) {
        return (
            <Card>
                <CardHeader title="No database" icon="database" description="This site has no managed database." />
            </Card>
        );
    }
    if (!backups) {
        return (
            // As wide and as high as the first card, so nothing jumps.
            <FormLayout aside={<span />}>
                <Card aria-busy="true" className="min-h-[470px] sm:min-h-[377px]">
                    <CardHeader title="Backups" icon="history" description="Reading the backups…" />
                </Card>
            </FormLayout>
        );
    }

    return (
        <LoadedPanel
            siteId={siteId}
            siteName={siteName}
            ready={ready}
            backups={backups}
            active={active}
            keyProps={{ backupKey: backups.backup_key, canDownload: backups.can_download_key, reload }}
        />
    );
}

function LoadedPanel({
    siteId,
    siteName,
    ready,
    backups,
    active,
    keyProps,
}: {
    siteId: string;
    siteName: string;
    ready: boolean;
    backups: SiteBackups;
    active: boolean;
    keyProps: { backupKey: BackupKey | null; canDownload: boolean; reload: string[] };
}) {
    const { rows, total, restore, deploy_again, last_good, storage, disk, plan, can_start, can_manage } = backups;
    const known = useMemo(
        () => (last_good && !rows.some(({ id }) => id === last_good.id) ? [...rows, last_good] : rows),
        [rows, last_good],
    );
    const keySaved = Boolean(backups.backup_key?.downloaded_at);
    const blocked = backups.needs_agent
        ? `${backups.needs_agent.name} needs the Sokmo agent first`
        : keySaved
          ? undefined
          : 'The backup key must be saved first';
    const restoreBlocked = backups.needs_agent
        ? blocked
        : restoreOpen(restore)
          ? 'Finish the open restore first'
          : undefined;
    const canBackUp = ready && storage.length > 0;
    const { ask, start, dialogs } = useBackupDialogs({
        backups: known,
        canManage: can_manage,
        restoreBlocked,
        disk,
        onOlder: showCopies,
        starting:
            can_start && canBackUp
                ? { storage, blocked: active ? 'A backup of this site is on its way' : blocked }
                : undefined,
    });
    const on = plan !== null && plan.every !== 'off';

    return (
        <>
            <FormLayout
                aside={
                    <>
                        <KeyCard {...keyProps} />
                        {backups.app_key === 'saved' && <AppKeyCard />}
                        <Context icon="help" title="Good to know">
                            <p>
                                Once a week, at a quiet hour, Sokmo restores the newest copy into a database of its own
                                on the server, counts what is in it and removes it. The site is not touched.
                            </p>
                            <p>{notCovered}</p>
                            {last_good?.restore_off && <p>{last_good.restore_off}</p>}
                        </Context>
                    </>
                }
            >
                {ready && backups.needs_agent && <AgentNotice servers={[backups.needs_agent]} />}
                {canBackUp && <KeyNotice {...keyProps} />}
                {(canBackUp || rows.length > 0) && backups.app_key === 'server' && (
                    <AppKeyNotice siteId={siteId} canSave={can_start} />
                )}
                {(canBackUp || rows.length > 0) && backups.app_key === 'changing' && (
                    <Banner
                        folded
                        tone="warn"
                        icon="ssh-key"
                        title="The server does not have the new app key yet."
                        actions={
                            <Button size="sm" variant="default" href={`/sites/${siteId}/environment`}>
                                Open the environment
                            </Button>
                        }
                    >
                        The app may still encrypt with the old key, and Sokmo has only the new one. If the server is
                        lost now, nobody can read what the old key encrypted. This ends when the server has the new key.
                    </Banner>
                )}
                {deploy_again && !(restore?.status === 'ready' && restore.deploy_again) && (
                    <Banner
                        tone="warn"
                        icon="rollback"
                        title="The live release ran its migrations only in the restored database."
                    >
                        The site uses its own database again, which does not have them yet. Deploy the site again.
                    </Banner>
                )}
                {restore && (
                    <RestoreCard
                        key={restore.id}
                        restore={restore}
                        siteName={siteName}
                        disk={disk}
                        canManage={can_manage}
                    />
                )}
                {canBackUp || rows.length > 0 ? (
                    <SafetyCard
                        backups={backups}
                        known={known}
                        onOpen={(id) => {
                            const found = known.find((backup) => backup.id === id);
                            if (found) ask('details', found);
                        }}
                        actions={
                            <>
                                {last_good && canRestore(last_good, can_manage) && (
                                    <Button
                                        size="sm"
                                        variant="default"
                                        aria-haspopup="dialog"
                                        disabled={Boolean(restoreBlocked ?? last_good.restore_off)}
                                        title={restoreBlocked ?? last_good.restore_off ?? undefined}
                                        onClick={() => ask('restore', last_good)}
                                    >
                                        Restore
                                    </Button>
                                )}
                                {can_start && canBackUp && (
                                    <Button
                                        size="sm"
                                        variant="primary"
                                        icon="backup"
                                        aria-haspopup="dialog"
                                        disabled={active || Boolean(blocked)}
                                        title={blocked}
                                        onClick={() => start(siteId)}
                                    >
                                        Back up now
                                    </Button>
                                )}
                            </>
                        }
                        next={
                            active || blocked || !canBackUp
                                ? null
                                : can_start
                                  ? 'Press Back up now to make one.'
                                  : 'Ask a deployer or admin of this team to make one now.'
                        }
                        test={
                            last_good || backups.tests.passed || backups.tests.last ? (
                                <RestoreTest
                                    siteId={siteId}
                                    tests={backups.tests}
                                    planned={on}
                                    canTest={can_start && last_good !== null}
                                    blocked={backups.needs_agent ? blocked : undefined}
                                />
                            ) : null
                        }
                        foot={
                            canBackUp && on && !blocked ? (
                                <PlanLine siteId={siteId} siteName={siteName} backups={backups} />
                            ) : null
                        }
                    />
                ) : (
                    <EmptyState
                        art="storage"
                        level="h3"
                        title={storage.length === 0 ? 'Connect a bucket first' : 'No backups yet'}
                        action={
                            storage.length === 0 &&
                            can_manage && <EmptyStateAction href="/storage">Open Storage</EmptyStateAction>
                        }
                    >
                        {!ready
                            ? 'Finish the site setup first.'
                            : can_manage
                              ? 'Backups go to an S3-compatible bucket of yours.'
                              : 'Ask an owner or admin to connect a bucket. Backups go there.'}
                    </EmptyState>
                )}
                {canBackUp && !on && !blocked && <PlanCard siteId={siteId} siteName={siteName} backups={backups} />}
                {rows.length > 0 && (
                    <Card as="section" aria-labelledby="site-backups-title" className="scroll-mt-3">
                        <CardHeader id="site-backups-title" icon="history" title="Copies" description="Newest first" />
                        <BackupList backups={rows} canStop={can_start} onOpen={(backup) => ask('details', backup)} />
                        {total > rows.length && (
                            <p className="border-t border-line px-4 py-3 text-[12px] text-fg-muted">
                                {olderWords(rows.length, total)} Older ones are in{' '}
                                <Link href="/backups?view=history" className="tap-compact text-fg underline">
                                    the team’s history
                                </Link>
                                .
                            </p>
                        )}
                    </Card>
                )}
            </FormLayout>
            {dialogs}
        </>
    );
}

/** The app encrypts with a key that its first deploy made on the server. */
function AppKeyNotice({ siteId, canSave }: { siteId: string; canSave: boolean }) {
    const form = useForm({});
    const errors = form.errors as Record<string, string | undefined>;
    return (
        <Banner
            folded
            tone="warn"
            icon="ssh-key"
            title="The app key is only on the server."
            detail={
                errors.app_key && (
                    <div className="mt-2">
                        <FormAlert messages={[errors.app_key]} />
                    </div>
                )
            }
            actions={
                canSave && (
                    <Button
                        size="sm"
                        variant="default"
                        loading={form.processing}
                        loadingText="Saving"
                        onClick={() => form.post(`/sites/${siteId}/app-key`, { preserveScroll: true })}
                    >
                        Save it in Sokmo
                    </Button>
                )
            }
        >
            If the server is lost, nobody can read the encrypted data in a backup, such as two-factor secrets. Sokmo
            also saves the key by itself after the next deploy.
        </Banner>
    );
}

function AppKeyCard() {
    const roomy = useRoomy();
    const words = 'A restored database needs it to read its encrypted data. Sokmo has a copy, encrypted.';
    if (!roomy) {
        return (
            <FoldedCard icon="ssh-key" title="App key" line="Saved in Sokmo">
                <p className="text-[13px] leading-relaxed text-fg-muted">{words}</p>
            </FoldedCard>
        );
    }
    return (
        <Card as="section">
            <CardHeader icon="ssh-key" title="App key saved" />
            <p className="px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">{words}</p>
        </Card>
    );
}

/** Is this site safe? One sentence, then the nights behind it. */
function SafetyCard({
    backups,
    known,
    actions,
    next,
    test,
    foot,
    onOpen,
}: {
    backups: SiteBackups;
    known: Backup[];
    actions: ReactNode;
    /** What to do about a copy that is not there. */
    next: string | null;
    test: ReactNode;
    foot: ReactNode;
    onOpen: (id: string) => void;
}) {
    const [table, setTable] = useState(false);
    const { rows, plan, last_good, tests, storage, other_database } = backups;
    // A copy that is no longer in the list cannot be opened.
    const nights = useMemo(
        () =>
            backups.nights.map((night) =>
                known.some(({ id }) => id === night.backup_id) ? night : { ...night, backup_id: null },
            ),
        [backups.nights, known],
    );
    const states = nights.map((night) => night.state);
    const strip = enoughNights(states);
    const without = nightsWithout(states);
    const running = rows.find(({ status }) => status === 'running');
    const firstFailed = last_good === null && rows[0]?.status === 'failed';
    // The mark, the colour and the reason are those of the last night.
    const last = nights[lastNight(states)];
    const trouble: NightState | null = without > 0 ? last.state : plan?.failing || firstFailed ? 'failed' : null;
    const why = without > 0 ? nightNote(last) : firstFailed && !running ? rows[0].error : null;
    const keepsOld = plan?.keeps_old === 'backup' && plan.state === 'problem';
    const good: NightState = last_good ? (last_good.tested_at ? 'tested' : 'saved') : 'unknown';
    // A copy that does not restore is as bad as none.
    const broken = tests.last?.status === 'failed';
    const state = running ? 'running' : (trouble ?? (broken || other_database ? 'failed' : good));
    const tone = trouble && toneText[nightWords[trouble].tone];

    return (
        <Card as="section" aria-labelledby="safety-title" className="flex flex-col gap-4 py-4">
            <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-3 px-4">
                <div className="flex min-w-0 flex-[1_1_300px] gap-3">
                    <NightMark state={state} size={14} className="mt-[5px]" />
                    <div className="flex min-w-0 flex-col gap-1">
                        {other_database && (
                            <p className={cn('text-[13.5px] leading-6 font-medium text-pretty', toneText.bad)}>
                                {other_database}
                            </p>
                        )}
                        <h2 id="safety-title" className="text-[15px] leading-6 font-medium text-pretty text-fg">
                            {without > 1 && <span className={cn(tone)}>No copy for {plural(without, 'night')}. </span>}
                            {broken && without <= 1 && <span className={toneText.bad}>A copy did not restore. </span>}
                            {last_good ? (
                                <>
                                    Last copy: <Time at={last_good.started_at ?? last_good.created_at} mode="near" />,{' '}
                                    {formatBytes(last_good.bytes)}.
                                </>
                            ) : running ? (
                                'The first copy is on its way.'
                            ) : rows[0]?.status === 'failed' ? (
                                'There is no copy yet. The last try failed.'
                            ) : (
                                'There is no copy of this database yet.'
                            )}
                        </h2>
                        {(why || without === 1) && (
                            <p className={cn('text-[12.5px] leading-relaxed [overflow-wrap:anywhere]', tone)}>
                                {without === 1 &&
                                    `The copy of last night ${last.state === 'failed' ? 'failed' : 'was missed'}. `}
                                {why}
                            </p>
                        )}
                        {plan?.keeps_old === 'restore_test' && (
                            <p className="text-[12.5px] leading-relaxed text-fg-2">
                                Until a restore test works, Sokmo deletes no old copies.
                            </p>
                        )}
                        {trouble && !running && (next || keepsOld) && (
                            <p className="text-[12.5px] leading-relaxed text-fg-2">
                                {next} {keepsOld && 'Until a new backup works, Sokmo deletes no old ones.'}
                            </p>
                        )}
                    </div>
                </div>
                <div className="ml-auto flex items-center gap-2">{actions}</div>
            </div>
            {strip ? (
                <div className="flex flex-col gap-1 px-4">
                    <div className="flex items-center justify-between gap-3">
                        <h3 className="text-[12px] text-fg-muted">Last {nights.length} nights</h3>
                        <TableToggle on={table} onChange={setTable} />
                    </div>
                    <NightStrip nights={nights} table={table} onOpen={onOpen} />
                </div>
            ) : (
                <div className="mx-4 rounded-md border border-line bg-subtle px-3 py-4">
                    {(last_good ?? running) ? (
                        <BackupWay backup={(running ?? last_good)!} />
                    ) : (
                        <FirstWay bucket={storage[0] ? `${storage[0].name} (${storage[0].bucket})` : null} />
                    )}
                </div>
            )}
            {test}
            {foot && <div className="-mb-4 border-t border-line px-4 py-2.5">{foot}</div>}
        </Card>
    );
}

const planned = (siteId: string, siteName: string, { plan, last_good }: SiteBackups): PlannedSite => ({
    id: siteId,
    name: siteName,
    every: plan?.every ?? 'off',
    keep_days: plan?.keep_days ?? null,
    storage: plan?.storage ?? null,
    bytes: last_good?.bytes ?? null,
});

/** The schedule while it is on: when the next copy comes, and how to change that. */
function PlanLine({ siteId, siteName, backups }: { siteId: string; siteName: string; backups: SiteBackups }) {
    const [choosing, setChoosing] = useState(false);
    const plan = backups.plan!;
    return (
        <div className="flex items-center justify-between gap-3">
            <p className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[12.5px] leading-relaxed text-fg-muted">
                <span className="text-fg-2">
                    Next copy <Time at={plan.next_run_at} mode="near" fallback="soon" />
                </span>
                <span>
                    {planWords(plan.every, plan.keep_days)}
                    {plan.storage_name && ` in ${plan.storage_name}`}
                </span>
            </p>
            {backups.can_start && (
                <Button
                    size="sm"
                    variant="default"
                    aria-haspopup="dialog"
                    aria-label="Change the schedule"
                    onClick={() => setChoosing(true)}
                >
                    Change
                </Button>
            )}
            <PlanDialog
                open={choosing}
                onClose={() => setChoosing(false)}
                sites={[planned(siteId, siteName, backups)]}
                storage={backups.storage}
                canShorten={backups.can_manage}
            />
        </div>
    );
}

/** No schedule yet. Turning it on with what Sokmo suggests is one press. */
function PlanCard({ siteId, siteName, backups }: { siteId: string; siteName: string; backups: SiteBackups }) {
    const [choosing, setChoosing] = useState(false);
    const form = useForm({ sites: [siteId] });
    const { plan, storage, can_start, can_manage } = backups;
    const errors = form.errors as Record<string, string | undefined>;
    const place = storage.find((option) => option.id === plan?.storage) ?? storage[0];
    // Never shorter than the last choice: that would delete older backups.
    const keep = Math.max(suggested.keep_days, plan?.keep_days ?? 0);

    function turnOn() {
        form.transform((data) => ({ ...data, every: suggested.every, keep_days: keep, storage: place.id }));
        form.put('/backup-plans', { preserveScroll: true, preserveState: true });
    }

    return (
        <Card as="section" aria-labelledby="site-plan-title">
            <CardHeader
                id="site-plan-title"
                icon="scheduler"
                title="Backups do not run by themselves"
                actions={
                    can_start && (
                        <>
                            <Button
                                size="sm"
                                variant="default"
                                aria-haspopup="dialog"
                                disabled={form.processing}
                                onClick={() => setChoosing(true)}
                            >
                                Choose
                            </Button>
                            <Button
                                size="sm"
                                variant="primary"
                                loading={form.processing}
                                loadingText="Turning on"
                                onClick={turnOn}
                            >
                                Turn on daily backups
                            </Button>
                        </>
                    )
                }
            />
            <div className="flex flex-col gap-2 px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                <p>
                    {can_start ? (
                        <>
                            Every day at night, kept for {keep} days in {place.name}. {suggestedWhy}
                        </>
                    ) : (
                        'Ask a deployer or admin of this team to turn it on.'
                    )}
                </p>
                <FormAlert messages={[errors.plan, errors.storage, errors.keep_days]} />
            </div>
            <PlanDialog
                open={choosing}
                onClose={() => setChoosing(false)}
                sites={[planned(siteId, siteName, backups)]}
                storage={storage}
                canShorten={can_manage}
            />
        </Card>
    );
}
