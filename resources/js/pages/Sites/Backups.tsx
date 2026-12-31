import { Link, router, useForm } from '@inertiajs/react';
import { useEffect, useMemo, useState, type ReactNode } from 'react';

import { PlanDialog, suggested, suggestedWhy, type PlannedSite } from '@/components/BackupPlan';
import {
    AgentButton,
    AgentNotice,
    agentWhy,
    BackupList,
    backupActive,
    canRestore,
    KeyButton,
    useBackupDialogs,
    waitingFor,
} from '@/components/Backups';
import { Banner } from '@/components/Banner';
import { FirstCopyCard, FirstCopyFailed } from '@/components/backups/FirstCopy';
import { AnswerCard } from '@/components/backups/AnswerCard';
import { InEachBackup } from '@/components/backups/InEachBackup';
import { NextBackup, NightsCard, ScheduleRow } from '@/components/backups/Nights';
import type { NextStep } from '@/components/backups/NoCopies';
import { RecoveryKeys } from '@/components/backups/RecoveryKeys';
import { RestoreTest } from '@/components/backups/RestoreTest';
import { leadOf, StateCard } from '@/components/backups/StateCard';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { FormAlert } from '@/components/FormAlert';
import { Eye, Moon } from '@/components/icons';
import { olderWords, RestoreCard, restoreMoving, restoreOpen } from '@/components/Restore';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { FormLayout } from '@/layouts/FormLayout';
import { NO_BACKUPS } from '@/lib/databaseChoice';
import { placeName, planPlace } from '@/lib/backups';
import { canMove } from '@/lib/motion';
import { firstRunOf, safetyOf } from '@/lib/safety';
import type { BackupKey } from '@/types/models';
import type { Leftover, SiteBackups } from '@/types/pages';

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
    domain = siteName,
    serverName,
    hasDatabase = true,
    ready,
    backups,
}: {
    siteId: string;
    siteName: string;
    domain?: string;
    /** The server of the site. Its database can be on another one. */
    serverName?: string;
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
            <FormLayout aside={null}>
                <Card aria-busy="true" className="min-h-[430px] sm:min-h-[250px]">
                    <CardHeader title="Backups" icon="history" description="Reading the backups…" />
                </Card>
            </FormLayout>
        );
    }

    return (
        <LoadedPanel
            siteId={siteId}
            siteName={siteName}
            domain={domain}
            serverName={serverName}
            ready={ready}
            backups={backups}
            active={active}
            keyProps={{ backupKey: backups.backup_key, canDownload: backups.can_download_key, reload }}
        />
    );
}

function unfinishedUnknown(backups: SiteBackups) {
    return backups.rows.some((copy) => copy.status === 'unknown' && copy.finished_at === null);
}

function startBlock(backups: SiteBackups) {
    if (unfinishedUnknown(backups)) {
        return 'Update Sokmo before starting another backup.';
    }
    if (backups.needs_agent) return `${backups.needs_agent.name} needs the Sokmo agent first`;
    if (!backups.backup_key?.downloaded_at) return 'The backup key must be downloaded first';
}

function testBlock(backups: SiteBackups, blocked?: string) {
    if (backups.tests.unknown_restore) return 'Update Sokmo before starting another restore or test.';
    return backups.needs_agent ? blocked : undefined;
}

function LoadedPanel({
    siteId,
    siteName,
    domain,
    serverName,
    ready,
    backups,
    active,
    keyProps,
}: {
    siteId: string;
    siteName: string;
    domain: string;
    serverName?: string;
    ready: boolean;
    backups: SiteBackups;
    active: boolean;
    keyProps: { backupKey: BackupKey | null; canDownload: boolean; reload: string[] };
}) {
    const { rows, total, restore, deploy_again, last_good, storage, disk, plan, tests, can_start, can_manage } =
        backups;
    const known = useMemo(
        () => (last_good && !rows.some(({ id }) => id === last_good.id) ? [...rows, last_good] : rows),
        [rows, last_good],
    );
    const hasKey = Boolean(backups.backup_key?.downloaded_at);
    const blocked = startBlock(backups);
    const testBlocked = testBlock(backups, blocked);
    const restoreBlocked = testBlocked ?? (restoreOpen(restore) ? 'Finish the open restore first' : undefined);
    const canBackUp = ready && storage.length > 0;
    const { ask, start, sending, asks, dialogs } = useBackupDialogs({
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
    const turnOn = useTurnOn(siteId, siteName, backups);
    const on = plan !== null && plan.every !== 'off';
    const run = firstRunOf(backups);
    const safety = safetyOf(backups);
    // Until there is a copy, one card says what is missing. No other notice stands beside it.
    const begun = last_good !== null;
    const keeper = disk && serverName && disk.server !== serverName ? disk.server : null;

    const lead = leadOf(safety, backups);
    const calm = begun && lead === 'backup';
    const backUp = (label: string, variant: 'primary' | 'default' | 'invisible') =>
        can_start &&
        canBackUp && (
            <Button
                size="sm"
                variant={variant}
                icon="backup"
                aria-haspopup={asks ? 'dialog' : undefined}
                loading={sending}
                loadingText="Starting"
                disabled={(active && run?.retry == null) || Boolean(blocked)}
                title={blocked}
                onClick={() => start(siteId)}
            >
                {label}
            </Button>
        );
    const openCopy = (id: string) => {
        const found = known.find((backup) => backup.id === id);
        if (found) ask('details', found);
    };
    const schedule =
        canBackUp && !blocked && (begun || run) && run?.state !== 'making' ? (
            on ? (
                <NextBackup
                    backups={backups}
                    change={can_start && <ChangePlan siteId={siteId} siteName={siteName} backups={backups} />}
                />
            ) : (
                (begun || run?.state === 'failed') && (
                    <NoSchedule turnOn={turnOn} canStart={can_start} inFirstCard={begun && lead === 'schedule'} />
                )
            )
        ) : null;

    return (
        <>
            <FormLayout aside={null}>
                {begun && ready && backups.needs_agent && <AgentNotice servers={[backups.needs_agent]} />}
                {(!begun || run) && backups.other_database && (
                    <Banner tone="bad" icon="database" title="Sokmo would copy another database.">
                        {backups.other_database}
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
                <Leftovers leftovers={backups.leftovers ?? []} />
                {restore && (
                    <RestoreCard
                        key={restore.id}
                        restore={restore}
                        siteName={siteName}
                        disk={disk}
                        canManage={can_manage}
                        retryBlocked={restoreBlocked}
                    />
                )}
                {tests.unknown_restore && (
                    <Banner
                        tone="warn"
                        icon="database"
                        title="This version of Sokmo cannot read an unfinished restore."
                    >
                        {restoreBlocked}
                    </Banner>
                )}
                {run?.state === 'making' ? (
                    <FirstCopyCard
                        run={run}
                        domain={domain}
                        running={tests.running}
                        elsewhere={keeper}
                        waits={
                            run.copy.status === 'queued'
                                ? waitingFor(run.copy)
                                : run.copy.status === 'succeeded' && tests.running?.waiting
                                  ? 'The copy is outside your server. Sokmo opens it as soon as the server is free.'
                                  : (tests.running?.note ?? null)
                        }
                        action={
                            can_start &&
                            run.copy.status === 'succeeded' &&
                            tests.running && <StopTest id={tests.running.id} />
                        }
                    />
                ) : run?.state === 'failed' ? (
                    <FirstCopyFailed
                        run={run}
                        plan={plan}
                        actions={(variant) => backUp('Try again', variant)}
                        canManage={can_manage}
                    />
                ) : !begun ? (
                    <FirstStep
                        ready={storage.length > 0}
                        stopped={run?.state === 'stopped'}
                        unknown={rows.some((copy) => copy.status === 'unknown')}
                        step={nextStep({ ready, backups, keyProps, on, turnOn, backUp })}
                    />
                ) : (
                    <StateCard
                        safety={safety}
                        backups={backups}
                        copy={last_good}
                        actions={
                            <>
                                <Button
                                    size="sm"
                                    variant="default"
                                    icon={Eye}
                                    aria-haspopup="dialog"
                                    onClick={() => ask('details', last_good)}
                                >
                                    View copy
                                </Button>
                                {last_good.restore_off ? (
                                    // Sokmo opens these copies to test them, but a person brings one back.
                                    <Button
                                        size="sm"
                                        variant="default"
                                        icon="rollback"
                                        aria-haspopup="dialog"
                                        title={last_good.restore_off}
                                        onClick={() => ask('hand', last_good)}
                                    >
                                        Restore by hand
                                    </Button>
                                ) : (
                                    canRestore(last_good, can_manage) && (
                                        <Button
                                            size="sm"
                                            variant="default"
                                            icon="rollback"
                                            aria-haspopup="dialog"
                                            disabled={Boolean(restoreBlocked)}
                                            title={restoreBlocked}
                                            onClick={() => ask('restore', last_good)}
                                        >
                                            Restore
                                        </Button>
                                    )
                                )}
                                {/* Without the key none can start, and the button beside it is what helps. */}
                                {hasKey && backUp('Back up now', calm && !blocked ? 'primary' : 'default')}
                                {lead === 'key' && keyProps.canDownload && <KeyButton first reload={keyProps.reload} />}
                                {lead === 'schedule' && canBackUp && can_start && turnOn.button('primary')}
                                {lead === 'storage' && (
                                    <Button size="sm" variant="primary" href="/storage">
                                        Open Storage
                                    </Button>
                                )}
                                {lead === 'environment' && can_start && (
                                    <Button size="sm" variant="primary" href={`/sites/${siteId}/environment`}>
                                        Open the environment
                                    </Button>
                                )}
                            </>
                        }
                        test={
                            <RestoreTest
                                siteId={siteId}
                                tests={tests}
                                planned={on}
                                canTest={can_start}
                                blocked={testBlocked}
                                lead={lead === 'test'}
                            />
                        }
                    />
                )}
                <NightsCard backups={backups} known={known} schedule={schedule} onOpen={openCopy} />
                {rows.length > 0 && (
                    <Card as="section" aria-labelledby="site-backups-title" className="scroll-mt-3">
                        <CardHeader
                            id="site-backups-title"
                            title="Copies"
                            icon="history"
                            description="Newest first"
                            beside
                        />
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
                <InEachBackup backups={backups} />
                <RecoveryKeys siteId={siteId} backups={backups} reload={keyProps.reload} />
            </FormLayout>
            {turnOn.dialog}
            {dialogs}
        </>
    );
}

/** Before the first copy: the data is in one place only, with one step to do. */
function FirstStep({
    ready,
    stopped,
    unknown,
    step,
}: {
    ready: boolean;
    stopped: boolean;
    unknown: boolean;
    step: NextStep;
}) {
    return (
        <AnswerCard
            id="no-copies-title"
            tone="plain"
            way={ready ? 'ready' : 'nowhere'}
            title={unknown ? 'No confirmed copy yet' : 'No copies yet'}
            actions={step.action}
        >
            {!unknown && (
                <p>
                    {stopped && 'The first copy was stopped. '}If this server is lost today, its data is lost with it.
                </p>
            )}
            <div className="text-fg-muted">{step.words}</div>
        </AnswerCard>
    );
}

/** What a restore or a test left on the server, until it is gone. */
function Leftovers({ leftovers }: { leftovers: Leftover[] }) {
    if (leftovers.length === 0) return null;
    const server = leftovers.find((left) => left.server)?.server ?? 'its server';
    const many = leftovers.length > 1;
    const it = many ? 'they' : 'it';
    const why = {
        old_agent: `Update sokmo-agent on ${server} to 0.17.0 or later. Then Sokmo removes ${many ? 'them' : 'it'} by itself.`,
        working: `PostgreSQL on ${server} still works on ${many ? 'them' : 'it'}. Sokmo asks again by itself.`,
        unproven: `Nothing on ${server} proves that ${it} came from this site, so ${it} ${many ? 'stay' : 'stays'} there. The next restore or test may clear ${many ? 'them' : 'it'}.`,
        silent: `Sokmo does not know whether ${it} ${many ? 'are' : 'is'} still on ${server}, and keeps asking.`,
    };
    const reasons = [...new Set(leftovers.map(({ reason }) => reason ?? 'silent'))];
    return (
        <Banner
            folded
            tone="warn"
            icon="database"
            title={
                many
                    ? `Restores that were cut off may have left ${leftovers.length} temporary databases.`
                    : 'A restore that was cut off may have left a temporary database.'
            }
            meta={leftovers.map(({ name }) => name).join(', ')}
        >
            The site’s own database is not touched. {reasons.map((reason) => why[reason]).join(' ')}
        </Banner>
    );
}

/** The one thing between this site and its first copy. */
function nextStep({
    ready,
    backups,
    keyProps,
    on,
    turnOn,
    backUp,
}: {
    ready: boolean;
    backups: SiteBackups;
    keyProps: { canDownload: boolean; reload: string[] };
    on: boolean;
    turnOn: TurnOn;
    backUp: (label: string, variant: 'primary' | 'invisible') => ReactNode;
}): NextStep {
    const { storage, needs_agent: old, backup_key, can_start, can_manage } = backups;
    if (unfinishedUnknown(backups)) {
        return { words: 'Sokmo cannot read an unfinished backup. Update Sokmo before starting another one.' };
    }
    if (!ready) return { words: 'Finish the site setup first.' };
    if (storage.length === 0) {
        return can_manage
            ? {
                  words: 'First connect a bucket: storage of your own, outside this server.',
                  action: (
                      <Button size="sm" variant="primary" href="/storage">
                          Open Storage
                      </Button>
                  ),
              }
            : { words: 'An owner or admin of this team connects a bucket first. Copies go there.' };
    }
    if (old) {
        return {
            words: can_manage
                ? `${old.name} needs one change first: Sokmo must reach it through its agent. ${agentWhy}`
                : `${old.name} needs the Sokmo agent first. Ask an owner or admin to switch it.`,
            action: can_manage && <AgentButton server={old} />,
        };
    }
    if (!backup_key?.downloaded_at) {
        return keyProps.canDownload
            ? {
                  words: 'First save your backup key. Copies are encrypted, and only this key opens them. Keep it outside your servers, such as in a password manager.',
                  action: <KeyButton first reload={keyProps.reload} />,
              }
            : {
                  words: 'The owner of this team must save the backup key first. Ask them to open Backups and download it.',
              };
    }
    if (!can_start) return { words: 'Ask a deployer or admin of this team to turn on backups.' };
    if (on) {
        const to = storage.find(({ id }) => id === backups.plan!.storage);
        return {
            words: (
                <>
                    The next copy {to ? `goes to ${placeName(to)}` : 'comes'}{' '}
                    <Time at={backups.plan!.next_run_at} mode="near" fallback="soon" />. You do not have to wait for it.
                </>
            ),
            action: backUp('Back up now', 'primary'),
        };
    }
    return {
        words: (
            <>
                Sokmo sends the first copy to {turnOn.place} at once and opens it to see that it works. After that one
                every night, kept for {turnOn.keep} days.
                <FormAlert messages={turnOn.errors} />
            </>
        ),
        action: (
            <>
                {backUp('Back up now', 'invisible')}
                {turnOn.choose}
                {turnOn.button('primary')}
            </>
        ),
    };
}

/** Calls off the test that opens the first copy. The copy stays. */
function StopTest({ id }: { id: string }) {
    const form = useForm({});
    return (
        <Button
            size="sm"
            variant="default"
            loading={form.processing}
            loadingText="Stopping"
            aria-label="Stop opening the copy"
            onClick={() => form.delete(`/restores/${id}/run`, { preserveScroll: true, preserveState: true })}
        >
            Stop
        </Button>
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

function ChangePlan({ siteId, siteName, backups }: { siteId: string; siteName: string; backups: SiteBackups }) {
    const [choosing, setChoosing] = useState(false);
    if (!backups.can_start) return null;
    return (
        <>
            <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => setChoosing(true)}>
                Change schedule
            </Button>
            <PlanDialog
                open={choosing}
                onClose={() => setChoosing(false)}
                sites={[planned(siteId, siteName, backups)]}
                storage={backups.storage}
                canShorten={backups.can_manage}
            />
        </>
    );
}

/** Turns the schedule on with what Sokmo suggests: one press, or a choice of one's own. */
function useTurnOn(siteId: string, siteName: string, backups: SiteBackups) {
    const [choosing, setChoosing] = useState(false);
    const form = useForm({ sites: [siteId] });
    const { plan, storage, can_manage } = backups;
    const errors = form.errors as Record<string, string | undefined>;
    const place = planPlace(backups);
    // Never shorter than the last choice: that would delete older backups.
    const keep = Math.max(suggested.keep_days, plan?.keep_days ?? 0);

    function turnOn() {
        form.transform((data) => ({ ...data, every: suggested.every, keep_days: keep, storage: place?.id }));
        form.put('/backup-plans', { preserveScroll: true, preserveState: true });
    }

    return {
        keep,
        place: place && placeName(place),
        errors: [errors.plan, errors.storage, errors.keep_days],
        choose: (
            <Button
                size="sm"
                variant="default"
                aria-haspopup="dialog"
                disabled={form.processing}
                onClick={() => setChoosing(true)}
            >
                Choose
            </Button>
        ),
        button: (variant: 'primary' | 'default') => (
            <Button size="sm" variant={variant} loading={form.processing} loadingText="Turning on" onClick={turnOn}>
                Turn on daily backups
            </Button>
        ),
        dialog: (
            <PlanDialog
                open={choosing}
                onClose={() => setChoosing(false)}
                sites={[planned(siteId, siteName, backups)]}
                storage={storage}
                canShorten={can_manage}
            />
        ),
    };
}
type TurnOn = ReturnType<typeof useTurnOn>;

/** There is a copy, but no schedule yet. */
function NoSchedule({
    turnOn,
    canStart,
    inFirstCard,
}: {
    turnOn: TurnOn;
    canStart: boolean;
    /** The first card has the button that turns it on. */
    inFirstCard: boolean;
}) {
    return (
        <ScheduleRow
            icon={Moon}
            title="Backups do not run by themselves"
            actions={
                canStart && (
                    <>
                        {turnOn.choose}
                        {!inFirstCard && turnOn.button('default')}
                    </>
                )
            }
        >
            <p>
                {canStart
                    ? `Sokmo suggests one every night, kept for ${turnOn.keep} days in ${turnOn.place}. ${suggestedWhy}`
                    : 'Ask a deployer or admin of this team to turn it on.'}
            </p>
            <FormAlert messages={turnOn.errors} />
        </ScheduleRow>
    );
}
