import { Link, router, useForm } from '@inertiajs/react';
import { useEffect, useMemo, useState, type ReactNode } from 'react';

import { notCovered, PlanDialog, suggested, suggestedWhy, type PlannedSite } from '@/components/BackupPlan';
import {
    AgentButton,
    AgentNotice,
    agentWhy,
    BackupList,
    backupActive,
    canRestore,
    FileButton,
    KeyButton,
    KeyCard,
    useBackupDialogs,
    waitingFor,
} from '@/components/Backups';
import { Banner } from '@/components/Banner';
import { FirstCopyCard, FirstCopyFailed } from '@/components/backups/FirstCopy';
import { NoCopies, type NextStep } from '@/components/backups/NoCopies';
import { RestoreTest } from '@/components/backups/RestoreTest';
import { FromNowOn, InTheCopy } from '@/components/backups/Safe';
import { StateCard } from '@/components/backups/StateCard';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { FormAlert } from '@/components/FormAlert';
import { FoldedCard } from '@/components/Phone';
import { olderWords, RestoreCard, restoreMoving, restoreOpen } from '@/components/Restore';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useRoomy } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { NO_BACKUPS } from '@/lib/databaseChoice';
import { databaseNames } from '@/lib/findings';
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
            domain={domain}
            serverName={serverName}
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
    const blocked = backups.needs_agent
        ? `${backups.needs_agent.name} needs the Sokmo agent first`
        : hasKey
          ? undefined
          : 'The backup key must be downloaded first';
    const restoreBlocked = backups.needs_agent
        ? blocked
        : restoreOpen(restore)
          ? 'Finish the open restore first'
          : undefined;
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

    return (
        <>
            <FormLayout
                aside={
                    <>
                        <KeyCard {...keyProps} />
                        {backups.app_key && backups.app_key !== 'server' && (
                            <AppKeyCard
                                siteId={siteId}
                                state={backups.app_key}
                                canDownload={backups.can_download_key}
                            />
                        )}
                        <Context icon="help" title="Good to know">
                            <p>
                                Once a week, at a quiet hour, Sokmo restores the newest copy into a database of its own
                                on the server, counts what is in it and removes it. The site is not touched.
                            </p>
                            {/* Beside a copy, the page shows it. */}
                            {!begun && <p>{notCovered}</p>}
                        </Context>
                    </>
                }
            >
                {begun && ready && backups.needs_agent && <AgentNotice servers={[backups.needs_agent]} />}
                {begun && backups.app_key === 'server' && !run && <AppKeyNotice siteId={siteId} canSave={can_start} />}
                {begun && backups.app_key === 'changing' && (
                    <Banner
                        folded
                        tone="warn"
                        icon="ssh-key"
                        title="The server may not have the newest app keys yet."
                        actions={
                            <Button size="sm" variant="default" href={`/sites/${siteId}/environment`}>
                                Open the environment
                            </Button>
                        }
                    >
                        Until the server has them, the app may use the old ones. Keep the old ones too: what they
                        encrypted can only be read with them.
                    </Banner>
                )}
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
                    />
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
                        actions={backUp('Try again', 'primary')}
                        canManage={can_manage}
                    />
                ) : !begun ? (
                    <NoCopies
                        from={disk?.server ?? serverName ?? 'Your server'}
                        what={domain}
                        to={storage[0]?.name ?? null}
                        toNote={storage[0]?.bucket ?? 'not connected yet'}
                        lost={
                            run?.state === 'stopped'
                                ? 'The first copy was stopped. If this server is lost today, its data is lost with it.'
                                : 'If this server is lost today, its data is lost with it.'
                        }
                        step={nextStep({ ready, backups, keyProps, on, turnOn, backUp })}
                    />
                ) : (
                    <>
                        <StateCard
                            safety={safety}
                            backups={backups}
                            known={known}
                            onOpen={(id) => {
                                const found = known.find((backup) => backup.id === id);
                                if (found) ask('details', found);
                            }}
                            actions={
                                <>
                                    {canRestore(last_good, can_manage) && !last_good.restore_off && (
                                        <Button
                                            size="sm"
                                            variant="default"
                                            aria-haspopup="dialog"
                                            disabled={Boolean(restoreBlocked)}
                                            title={restoreBlocked}
                                            onClick={() => ask('restore', last_good)}
                                        >
                                            Restore
                                        </Button>
                                    )}
                                    {backUp('Back up now', safety === 'key' ? 'default' : 'primary')}
                                </>
                            }
                            missing={
                                safety === 'key' && keyProps.canDownload && <KeyButton first reload={keyProps.reload} />
                            }
                            byHand={
                                last_good.restore_off && (
                                    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t border-line px-4 py-3 sm:px-5">
                                        <p className="min-w-0 flex-[1_1_16rem] text-[12.5px] leading-relaxed text-pretty text-fg-2">
                                            Sokmo opens copies of {databaseNames[last_good.program]} to test them. To
                                            bring one back, you restore it by hand for now.
                                        </p>
                                        <Button
                                            size="sm"
                                            variant="default"
                                            aria-haspopup="dialog"
                                            className="ml-auto"
                                            onClick={() => ask('hand', last_good)}
                                        >
                                            See how
                                        </Button>
                                    </div>
                                )
                            }
                            test={
                                <RestoreTest
                                    siteId={siteId}
                                    tests={tests}
                                    planned={on}
                                    canTest={can_start}
                                    blocked={backups.needs_agent ? blocked : undefined}
                                />
                            }
                        />
                        <InTheCopy backups={backups} />
                    </>
                )}
                {canBackUp && (begun || run?.state === 'failed') && !on && !blocked && (
                    <PlanCard turnOn={turnOn} canStart={can_start} />
                )}
                {canBackUp && (begun || run) && on && !blocked && run?.state !== 'making' && (
                    <FromNowOn
                        backups={backups}
                        change={<ChangePlan siteId={siteId} siteName={siteName} backups={backups} />}
                    />
                )}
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
            {turnOn.dialog}
            {dialogs}
        </>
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
        return {
            words: (
                <>
                    The next copy comes <Time at={backups.plan!.next_run_at} mode="near" fallback="soon" />. You do not
                    have to wait for it.
                </>
            ),
            action: backUp('Back up now', 'primary'),
        };
    }
    return {
        words: (
            <>
                Sokmo makes the first copy at once and opens it to see that it works. After that one every night, kept
                for {turnOn.keep} days.
                <FormAlert messages={turnOn.errors} />
            </>
        ),
        action: (
            <>
                {backUp('Back up now', 'invisible')}
                {turnOn.choose}
                {turnOn.button}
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

/** What the card says about the key that Sokmo has, and on a phone its second line. */
const appKeys = {
    saved: { title: 'App key saved', line: 'Saved in Sokmo', which: 'a copy, encrypted.' },
    kept: {
        title: 'App key saved',
        line: 'The one from the server',
        which: 'the key that was on the server, not the other one that was saved here.',
    },
    changing: {
        title: 'App key',
        line: 'The server may have another one',
        which: 'the newest keys. The server may still have the old ones, and the app may still use them.',
    },
    waiting: {
        title: 'App key',
        line: 'The app may use the old one',
        which: 'the newest keys. Until the app restarts, it may still use the old ones.',
    },
};

function AppKeyCard({
    siteId,
    state,
    canDownload,
}: {
    siteId: string;
    state: keyof typeof appKeys | 'unclear';
    canDownload: boolean;
}) {
    const roomy = useRoomy();
    const unclear = state === 'unclear';
    const { title, line, which } = unclear
        ? { title: 'App key', line: 'Sokmo cannot tell which one', which: '' }
        : appKeys[state];
    const holds = canDownload && state !== 'saved' ? 'Sokmo and the file have' : 'Sokmo has';
    const words = unclear
        ? 'Sokmo cannot tell which key the app uses. APP_KEY points to another value in .env, or is there twice with different values. Write the key itself under Environment.'
        : `A restored database needs it to read its encrypted data. ${holds} ${which}`;
    const button = !canDownload ? null : unclear ? (
        <Button size="sm" variant="default" href={`/sites/${siteId}/environment`}>
            Open the environment
        </Button>
    ) : (
        <FileButton
            url={`/sites/${siteId}/app-key/file`}
            words="Download app key"
            missing="Couldn’t get the app key. Try again."
            primary={false}
        />
    );
    if (!roomy) {
        return (
            <FoldedCard icon="ssh-key" title="App key" line={line}>
                <p className="text-[13px] leading-relaxed text-fg-muted">{words}</p>
                {button && <div className="flex justify-end">{button}</div>}
            </FoldedCard>
        );
    }
    return (
        <Card as="section">
            <CardHeader icon="ssh-key" title={title} actions={button} />
            <p className="px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">{words}</p>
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

/** No schedule yet. Turning it on with what Sokmo suggests is one press. */
/** Turns the schedule on with what Sokmo suggests: one press, or a choice of one's own. */
function useTurnOn(siteId: string, siteName: string, backups: SiteBackups) {
    const [choosing, setChoosing] = useState(false);
    const form = useForm({ sites: [siteId] });
    const { plan, storage, can_manage } = backups;
    const errors = form.errors as Record<string, string | undefined>;
    const place = storage.find((option) => option.id === plan?.storage) ?? storage[0];
    // Never shorter than the last choice: that would delete older backups.
    const keep = Math.max(suggested.keep_days, plan?.keep_days ?? 0);

    function turnOn() {
        form.transform((data) => ({ ...data, every: suggested.every, keep_days: keep, storage: place.id }));
        form.put('/backup-plans', { preserveScroll: true, preserveState: true });
    }

    return {
        keep,
        place: place?.name,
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
        button: (
            <Button size="sm" variant="primary" loading={form.processing} loadingText="Turning on" onClick={turnOn}>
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
function PlanCard({ turnOn, canStart }: { turnOn: TurnOn; canStart: boolean }) {
    return (
        <Card as="section" aria-labelledby="site-plan-title">
            <CardHeader
                id="site-plan-title"
                icon="scheduler"
                title="Backups do not run by themselves"
                actions={
                    canStart && (
                        <>
                            {turnOn.choose}
                            {turnOn.button}
                        </>
                    )
                }
            />
            <div className="flex flex-col gap-2 px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                <p>
                    {canStart
                        ? `Every day at night, kept for ${turnOn.keep} days in ${turnOn.place}. ${suggestedWhy}`
                        : 'Ask a deployer or admin of this team to turn it on.'}
                </p>
                <FormAlert messages={turnOn.errors} />
            </div>
        </Card>
    );
}
