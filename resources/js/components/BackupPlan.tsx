import { useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { CheckboxCard } from '@/components/Checkbox';
import { Choice, Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { formatBytes, plural } from '@/lib/format';
import type { BackupEvery, NewSitesPlan, PublicId, StorageOption } from '@/types/models';
import { named, Picker } from '@/components/Picker';

/** What Sokmo suggests, and why. */
export const suggested = { every: 'daily', keep_days: 14 } as const;
export const suggestedWhy = 'Two weeks leave you time to notice a mistake, and one copy a day costs little storage.';

export const notCovered = 'Only the database is backed up. Uploaded files and the .env file are not.';

/** How much the bucket holds once the schedule has run for as long as backups stay. */
function storageNeed(sites: PlannedSite[], every: BackupEvery, days: number): string {
    const copies = days * (every === 'six_hours' ? 4 : 1);
    const known = sites.flatMap((site) => site.bytes ?? []);
    if (known.length === 0) return `It needs storage for about ${copies} backups of each site.`;
    const total = formatBytes(known.reduce((sum, bytes) => sum + bytes, 0) * copies);
    return known.length === sites.length
        ? `It needs about ${total} of storage, by the size of the last backups.`
        : `It needs about ${total} of storage for the ${plural(known.length, 'site')} with a backup, and more for the others.`;
}

const keepChoices = [7, 14, 30, 90];

const everyWords: Record<BackupEvery, string> = { off: 'Off', daily: 'Every day', six_hours: 'Every 6 hours' };

/** "Every day, kept for 14 days", or "Off". */
export function planWords(every: BackupEvery, keepDays: number | null): string {
    return every === 'off' ? 'Off' : `${everyWords[every]}, kept for ${keepDays} days`;
}

export interface PlannedSite {
    id: PublicId;
    name: string;
    every: BackupEvery;
    keep_days: number | null;
    storage: string | null;
    /** The size of its last good backup. */
    bytes: number | null;
}

interface PlanDialogProps {
    open: boolean;
    onClose: () => void;
    sites: PlannedSite[];
    storage: StorageOption[];
    /** Keep backups for a shorter time, which deletes older ones. */
    canShorten: boolean;
    onSaved?: () => void;
    /** Ask about sites that get a database later too. With no sites, that is all it asks. */
    newSites?: NewSitesPlan | null;
    asksNewSites?: boolean;
}

/** Turns on, changes or turns off the schedule of one or many sites. */
export function PlanDialog({ open, onClose, sites, ...rest }: PlanDialogProps) {
    // What it shows stays until it has closed.
    const [shown, setShown] = useState(sites);
    if (open && sites !== shown) setShown(sites);
    const what = shown.length === 1 ? shown[0].name : shown.length === 0 ? 'new sites' : plural(shown.length, 'site');
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={<span className="[overflow-wrap:anywhere]">Backup schedule of {what}</span>}
            description={
                shown.some((site) => site.every === 'off')
                    ? 'The first copy starts at once, the next ones at night, between 01:00 and 05:00. Sites stay online.'
                    : 'Backups start at night, between 01:00 and 05:00. Sites stay online.'
            }
        >
            <PlanForm key={shown.map((site) => site.id).join()} sites={shown} onClose={onClose} {...rest} />
        </Dialog>
    );
}

/** The value all sites share, or null. */
function shared<T>(values: T[]): T | null {
    return values.every((value) => value === values[0]) ? (values[0] ?? null) : null;
}

function PlanForm({
    sites,
    storage,
    canShorten,
    onClose,
    onSaved,
    newSites = null,
    asksNewSites = false,
}: Omit<PlanDialogProps, 'open'>) {
    const onlyNew = sites.length === 0;
    const planned = sites.filter((site) => site.every !== 'off');
    const on = planned.length > 0 || (onlyNew && newSites !== null);
    const longest = Math.max(0, ...sites.map((site) => site.keep_days ?? 0));
    const shortest = canShorten ? 0 : longest;
    const last = shared(sites.map((site) => site.keep_days));
    const mixed =
        planned.length > 1 &&
        shared(planned.map(({ every, keep_days, storage }) => `${every} ${keep_days} ${storage}`)) === null;
    const place = shared(sites.map((site) => site.storage));
    const form = useForm({
        every: ((onlyNew ? newSites?.every : shared(planned.map((site) => site.every))) ??
            suggested.every) as BackupEvery,
        keep_days: Math.max((onlyNew ? newSites?.keep_days : last || longest) || suggested.keep_days, shortest),
        storage:
            storage.find((option) => option.id === (onlyNew ? newSites?.storage : place))?.id ?? storage[0]?.id ?? '',
        new_sites: true,
    });
    const { data, processing } = form;
    const errors = form.errors as Record<string, string | undefined>;
    const chosen = storage.find((option) => option.id === data.storage);
    const off = data.every === 'off';

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(({ new_sites, ...values }) => ({
            ...values,
            sites: sites.map((site) => site.id),
            ...(asksNewSites && { new_sites: new_sites && !off }),
        }));
        form.put('/backup-plans', {
            preserveScroll: true,
            preserveState: true,
            onSuccess: () => {
                onClose();
                onSaved?.();
            },
        });
    }

    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-5">
            <Choice<BackupEvery>
                legend="How often"
                column
                name="every"
                value={data.every}
                onChange={(every) => form.setData('every', every)}
                error={errors.every}
                options={[
                    { value: 'daily', label: 'Every day', description: 'Right for most sites' },
                    { value: 'six_hours', label: 'Every 6 hours', description: 'For data that changes all day' },
                    ...(on
                        ? [
                              {
                                  value: 'off' as const,
                                  label: 'Off',
                                  description: onlyNew ? 'You turn each site on yourself' : 'The backups you have stay',
                              },
                          ]
                        : []),
                ]}
            />
            {!off && (
                <>
                    <Field
                        label="Keep each backup for"
                        hint={
                            data.keep_days < longest
                                ? `Scheduled backups older than ${data.keep_days} days will be deleted. The last 3 good ones always stay.`
                                : shortest > keepChoices[0]
                                  ? 'Only an admin can choose a shorter time, because that deletes older backups.'
                                  : 'The last 3 good ones always stay. Backups you start yourself stay until you delete them.'
                        }
                        error={errors.keep_days}
                    >
                        {({ id, describedBy, invalid }) => (
                            <Picker
                                label="Keep each backup for"
                                id={id}
                                describedBy={describedBy}
                                invalid={invalid}
                                value={String(data.keep_days)}
                                options={keepChoices.map((days) => ({
                                    value: String(days),
                                    label: `${days} days`,
                                    badge: days === suggested.keep_days ? 'suggested' : undefined,
                                    disabled: days < shortest,
                                }))}
                                onChange={(days) => form.setData('keep_days', Number(days))}
                            />
                        )}
                    </Field>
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
                                value={data.storage}
                                options={named(storage)}
                                onChange={(id) => form.setData('storage', id)}
                            />
                        )}
                    </Field>
                    {asksNewSites && !onlyNew && (
                        <CheckboxCard
                            checked={data.new_sites}
                            onCheckedChange={(checked) => form.setData('new_sites', checked)}
                            label="New sites too"
                            description="A site you add later joins by itself, with the same choices."
                        />
                    )}
                    <div className="flex flex-col gap-1.5 text-[12.5px] leading-relaxed text-fg-muted">
                        {mixed && <p>These sites have different schedules now. All get this one.</p>}
                        {!on && <p>{suggestedWhy}</p>}
                        {!onlyNew && <p>{storageNeed(sites, data.every, data.keep_days)}</p>}
                        <p>{notCovered}</p>
                    </div>
                </>
            )}
            <FormAlert messages={[errors.plan, errors.sites]} />
            <ActionBar cancel={onClose} busy={processing}>
                <Button type="submit" variant="primary" loading={processing} loadingText="Saving">
                    {off ? 'Turn off' : on ? 'Save schedule' : 'Turn on backups'}
                </Button>
            </ActionBar>
        </form>
    );
}
