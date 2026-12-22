import { Link, router, useForm } from '@inertiajs/react';
import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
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
import { NightMark } from '@/components/backups/NightMark';
import { NightStrip } from '@/components/backups/NightStrip';
import { BackupWay, FirstWay } from '@/components/backups/Way';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { TableToggle } from '@/components/charts/ChartTable';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { named, Picker } from '@/components/Picker';
import { olderWords, RestoreCard, restoreMoving, restoreOpen } from '@/components/Restore';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { enoughNights, lastNight, nightsWithout } from '@/lib/backups';
import { formatBytes, plural } from '@/lib/format';
import type { Backup, BackupKey, NightState, StorageOption } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

const reload = ['backups'];

export function BackupsPanel({
    siteId,
    siteName,
    ready,
    backups,
}: {
    siteId: string;
    siteName: string;
    /** The site is set up, so it has a database. */
    ready: boolean;
    backups?: SiteBackups | null;
}) {
    useEffect(() => router.reload({ only: reload }), [siteId]);
    const active = backups?.rows.some(backupActive) ?? false;
    useLivePoll(active || restoreMoving(backups?.restore ?? null), 3000, reload, 'pause');

    if (!backups) {
        return (
            <Card>
                <CardHeader
                    title={backups === undefined ? 'Backups' : 'No database'}
                    icon="database"
                    description={backups === undefined ? 'Reading the backups…' : 'This site has no managed database.'}
                />
            </Card>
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
    const [asking, setAsking] = useState(false);
    const { rows, total, restore, last_good, storage, disk, plan, can_start, can_manage } = backups;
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
    const { ask, dialogs } = useBackupDialogs({ backups: known, canManage: can_manage, restoreBlocked, disk });
    const on = plan !== null && plan.every !== 'off';
    const canBackUp = ready && storage.length > 0;

    return (
        <>
            <FormLayout
                aside={
                    <>
                        <KeyCard {...keyProps} />
                        <Context icon="help" title="Good to know">
                            <p>
                                Sokmo does not test backups by itself yet. Restore one now and then to see that it
                                works. It goes into a new database, so the site is not touched.
                            </p>
                            <p>{notCovered}</p>
                        </Context>
                    </>
                }
            >
                {ready && backups.needs_agent && <AgentNotice servers={[backups.needs_agent]} />}
                {canBackUp && <KeyNotice {...keyProps} />}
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
                                        disabled={restoreBlocked !== undefined}
                                        title={restoreBlocked}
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
                                        onClick={() => setAsking(true)}
                                    >
                                        Back up now
                                    </Button>
                                )}
                            </>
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
                    <Card as="section" aria-labelledby="site-backups-title">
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
            <StartDialog open={asking} onClose={() => setAsking(false)} siteId={siteId} storage={storage} />
            {dialogs}
        </>
    );
}

/** Is this site safe? One sentence, then the nights behind it. */
function SafetyCard({
    backups,
    known,
    actions,
    foot,
    onOpen,
}: {
    backups: SiteBackups;
    known: Backup[];
    actions: ReactNode;
    foot: ReactNode;
    onOpen: (id: string) => void;
}) {
    const [table, setTable] = useState(false);
    const { rows, plan, last_good, last_tested_at, storage } = backups;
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
    const why = without > 0 ? nights[lastNight(states)].reason : null;
    const running = rows.find(({ status }) => status === 'running');
    const bad = plan?.failing || without > 1 || (last_good === null && rows[0]?.status === 'failed');
    const state: NightState = running
        ? 'running'
        : without > 0 || bad
          ? bad
              ? 'failed'
              : 'missed'
          : last_good
            ? last_good.tested_at
                ? 'tested'
                : 'saved'
            : 'unknown';

    return (
        <Card as="section" aria-labelledby="safety-title" className="flex flex-col gap-4 py-4">
            <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-3 px-4">
                <div className="flex min-w-0 flex-[1_1_300px] gap-3">
                    <NightMark state={state} size={14} className="mt-[5px]" />
                    <div className="flex min-w-0 flex-col gap-1">
                        <h2 id="safety-title" className="text-[15px] leading-6 font-medium text-pretty text-fg">
                            {without > 1 && (
                                <span className="text-danger-fg">No copy for {plural(without, 'night')}. </span>
                            )}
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
                        <p className="text-[12.5px] leading-relaxed text-fg-muted">
                            {without === 1 &&
                                `The copy of last night ${states[lastNight(states)] === 'failed' ? 'failed' : 'was missed'}. `}
                            {last_good?.tested_at ? (
                                <>
                                    Tested <Time at={last_good.tested_at} />.
                                </>
                            ) : last_tested_at ? (
                                <>
                                    An older copy was tested <Time at={last_tested_at} />.
                                </>
                            ) : (
                                last_good && 'No copy was tested yet. A restore tests one.'
                            )}
                        </p>
                        {(why ?? (last_good === null && !running ? rows[0]?.error : null)) && (
                            <p className="text-[12.5px] leading-relaxed [overflow-wrap:anywhere] text-danger-fg">
                                {why ?? rows[0]?.error}
                            </p>
                        )}
                        {plan?.keeps_old && plan.state === 'problem' && (
                            <p className="text-[12.5px] text-fg-muted">
                                Until a new backup works, Sokmo deletes no old ones.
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
                                loadingText="Turning on…"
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

function StartDialog({
    open,
    onClose,
    siteId,
    storage,
}: {
    open: boolean;
    onClose: () => void;
    siteId: string;
    storage: StorageOption[];
}) {
    const form = useForm({ storage: '' });
    const chosen = storage.find((option) => option.id === form.data.storage) ?? storage[0];
    const errors = form.errors as Record<string, string | undefined>;

    function close() {
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(() => ({ storage: chosen?.id }));
        form.post(`/sites/${siteId}/backups`, { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title="Back up now"
            description="The site stays online. If you deploy meanwhile, the deploy goes first and the backup runs again after it."
        >
            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                <Field
                    label="Storage connection"
                    hint={chosen && `Bucket ${chosen.bucket}${chosen.prefix ? `, folder ${chosen.prefix}` : ''}`}
                    error={errors.storage}
                >
                    {({ id, describedBy, invalid }) => (
                        <Picker
                            label="Storage connection"
                            id={id}
                            describedBy={describedBy}
                            invalid={invalid}
                            value={chosen?.id ?? ''}
                            options={named(storage)}
                            onChange={(id) => form.setData('storage', id)}
                        />
                    )}
                </Field>
                <FormAlert messages={[errors.backup]} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" variant="primary" loading={form.processing} loadingText="Starting…">
                        Back up now
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
