import { Link, router, useForm } from '@inertiajs/react';
import { useEffect, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { notCovered, PlanDialog, planWords, suggested, suggestedWhy } from '@/components/BackupPlan';
import { StatusPill } from '@/components/Badge';
import { AgentNotice, BackupList, KeyCard, KeyNotice, backupActive } from '@/components/Backups';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { olderWords, RestoreCard, restoreMoving, restoreOpen } from '@/components/Restore';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { formatBytes } from '@/lib/format';
import { backupCoverage, coverageLabel } from '@/lib/status';
import type { StorageOption } from '@/types/models';
import type { SiteBackups } from '@/types/pages';
import { named, Picker } from '@/components/Picker';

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
    const [asking, setAsking] = useState(false);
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

    const { rows, total, restore, last_good, storage, can_start, can_manage } = backups;
    const keyProps = { backupKey: backups.backup_key, canDownload: backups.can_download_key, reload };
    const keySaved = Boolean(backups.backup_key?.downloaded_at);
    const blocked = backups.needs_agent
        ? `${backups.needs_agent.name} needs the Sokmo agent first`
        : keySaved
          ? undefined
          : 'The backup key must be saved first';
    const start = can_start && ready && storage.length > 0 && (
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
    );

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
                {ready && storage.length > 0 && <KeyNotice {...keyProps} />}
                {restore && (
                    <RestoreCard key={restore.id} restore={restore} siteName={siteName} canManage={can_manage} />
                )}
                {ready && storage.length > 0 && !blocked && (
                    <PlanCard siteId={siteId} siteName={siteName} backups={backups} />
                )}
                {rows.length > 0 ? (
                    <Card as="section" aria-labelledby="site-backups-title">
                        <CardHeader
                            id="site-backups-title"
                            icon="history"
                            title="Backups"
                            description={
                                last_good?.finished_at ? (
                                    <>
                                        Last good backup <Time at={last_good.finished_at} focusable />
                                        {last_good.bytes !== null && `, ${formatBytes(last_good.bytes)}`}
                                    </>
                                ) : (
                                    'No good backup yet'
                                )
                            }
                            actions={start}
                        />
                        <BackupList
                            backups={rows}
                            canStop={can_start}
                            canManage={can_manage}
                            restoreBlocked={
                                backups.needs_agent
                                    ? blocked
                                    : restoreOpen(restore)
                                      ? 'Finish the open restore first'
                                      : undefined
                            }
                        />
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
                ) : (
                    <EmptyState
                        art="storage"
                        level="h3"
                        title={storage.length === 0 ? 'Connect a bucket first' : 'No backups yet'}
                        action={
                            storage.length === 0
                                ? can_manage && <EmptyStateAction href="/storage">Open Storage</EmptyStateAction>
                                : start
                        }
                    >
                        {!ready
                            ? 'Finish the site setup first.'
                            : storage.length === 0
                              ? can_manage
                                  ? 'Backups go to an S3-compatible bucket of yours.'
                                  : 'Ask an owner or admin to connect a bucket. Backups go there.'
                              : 'A backup is a full copy of this site’s database, encrypted on the server before it leaves.'}
                    </EmptyState>
                )}
            </FormLayout>
            <StartDialog open={asking} onClose={() => setAsking(false)} siteId={siteId} storage={storage} />
        </>
    );
}

/** The schedule. Turning it on with what Sokmo suggests is one press. */
function PlanCard({ siteId, siteName, backups }: { siteId: string; siteName: string; backups: SiteBackups }) {
    const [choosing, setChoosing] = useState(false);
    const form = useForm({ sites: [siteId] });
    const { plan, storage, can_start, can_manage } = backups;
    const errors = form.errors as Record<string, string | undefined>;
    const on = plan !== null && plan.every !== 'off';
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
                title="Schedule"
                actions={
                    can_start &&
                    (on ? (
                        <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => setChoosing(true)}>
                            Change
                        </Button>
                    ) : (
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
                    ))
                }
            />
            <div className="flex flex-col gap-2 px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                {on ? (
                    <>
                        <p className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                            <StatusPill tone={backupCoverage[plan.state].tone}>
                                {coverageLabel(plan.state, plan.failing)}
                            </StatusPill>
                            <span className="text-fg-2">{planWords(plan.every, plan.keep_days)}</span>
                            <Time at={plan.next_run_at} mode="datetime" prefix="Next " focusable />
                            {plan.storage_name && <span>in {plan.storage_name}</span>}
                        </p>
                        {plan.keeps_old && plan.state === 'problem' && (
                            <p>Until a new backup works, Sokmo deletes no old ones.</p>
                        )}
                    </>
                ) : (
                    <p>
                        {can_start ? (
                            <>
                                Every day at night, kept for {keep} days in {place.name}. {suggestedWhy}
                            </>
                        ) : (
                            'Backups do not run by themselves. Ask a deployer or admin of this team to turn it on.'
                        )}
                    </p>
                )}
                <p>{notCovered}</p>
                <FormAlert messages={[errors.plan, errors.storage, errors.keep_days]} />
            </div>
            <PlanDialog
                open={choosing}
                onClose={() => setChoosing(false)}
                sites={[
                    {
                        id: siteId,
                        name: siteName,
                        every: plan?.every ?? 'off',
                        keep_days: plan?.keep_days ?? null,
                        storage: plan?.storage ?? null,
                        bytes: backups.last_good?.bytes ?? null,
                    },
                ]}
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
