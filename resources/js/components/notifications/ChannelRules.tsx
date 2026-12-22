import { useId, useMemo, type ReactNode } from 'react';

import { Checkbox, CheckboxCard } from '@/components/Checkbox';
import { Field, Select, TextInput } from '@/components/Field';
import type { ChannelRuleSettings, EventTypeOption, MinSeverity } from '@/types/models';

/** The channel form's settings beyond its events. The switches keep the times while they are off. */
export interface RulesForm {
    min_severity: MinSeverity;
    time_zone: string;
    quiet: boolean;
    quiet_from: string;
    quiet_until: string;
    quiet_holds_down: boolean;
    digest: boolean;
    digest_at: string;
    escalate: boolean;
    escalate_after: number;
}

const levels: Array<{ value: MinSeverity; label: string }> = [
    { value: 'all', label: 'Everything ticked below' },
    { value: 'warning', label: 'Only warnings and problems' },
    { value: 'danger', label: 'Only problems' },
];

const waits: Array<[number, string]> = [
    [10, '10 minutes'],
    [15, '15 minutes'],
    [30, '30 minutes'],
    [60, '1 hour'],
    [120, '2 hours'],
    [240, '4 hours'],
];

function waitLabel(minutes: number): string {
    return waits.find(([value]) => value === minutes)?.[1] ?? `${minutes} minutes`;
}

function browserZone(): string {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
}

/** The form's start: the channel's settings, or good defaults behind switches that are off. */
export function rulesForm(channel?: Partial<ChannelRuleSettings>): RulesForm {
    // A channel that never used a time still has the zone it was created with.
    const usesZone = Boolean(channel?.quiet_from || channel?.digest_at);
    return {
        min_severity: channel?.min_severity ?? 'all',
        time_zone: (usesZone && channel?.time_zone) || browserZone(),
        quiet: Boolean(channel?.quiet_from),
        quiet_from: channel?.quiet_from ?? '22:00',
        quiet_until: channel?.quiet_until ?? '07:00',
        quiet_holds_down: channel?.quiet_holds_down ?? false,
        digest: Boolean(channel?.digest_at),
        digest_at: channel?.digest_at ?? '08:00',
        escalate: Boolean(channel?.escalate_after),
        escalate_after: channel?.escalate_after ?? 30,
    };
}

/** What the server saves: a switch that is off sends null. */
export function rulesPayload(form: RulesForm): ChannelRuleSettings {
    return {
        min_severity: form.min_severity,
        time_zone: form.time_zone,
        quiet_from: form.quiet ? form.quiet_from : null,
        quiet_until: form.quiet ? form.quiet_until : null,
        quiet_holds_down: form.quiet && form.quiet_holds_down,
        digest_at: form.digest ? form.digest_at : null,
        escalate_after: form.escalate ? form.escalate_after : null,
    };
}

export function rulesProblems(form: RulesForm): Record<string, string> {
    const problems: Record<string, string> = {};
    if (form.quiet && !form.quiet_from) problems.quiet_from = 'Pick when the quiet hours start.';
    if (form.quiet && !form.quiet_until) problems.quiet_until = 'Pick when the quiet hours end.';
    if (form.quiet && form.quiet_from && form.quiet_from === form.quiet_until) {
        problems.quiet_until = 'Pick an end that differs from the start.';
    }
    if (form.digest && !form.digest_at) problems.digest_at = 'Pick a time for the summary.';
    return problems;
}

const rank: Record<MinSeverity, number> = { all: 0, warning: 1, danger: 2 };

/** Whether a channel with this level ever hears about the event. */
export function reaches(event: EventTypeOption, level: MinSeverity): boolean {
    return rank[event.level ?? 'danger'] >= rank[level];
}

/** How important a message must be. Sits above the event list, which it narrows. */
export function LevelField({
    value,
    onChange,
    error,
}: {
    value: MinSeverity;
    onChange: (value: MinSeverity) => void;
    error?: string;
}) {
    return (
        <Field
            label="How important"
            hint="“Back to normal” always follows an alert that was sent here."
            error={error}
            className="max-w-sm"
        >
            {({ id, describedBy, invalid }) => (
                <Select
                    id={id}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={value}
                    onChange={(event) => onChange(event.target.value as MinSeverity)}
                >
                    {levels.map((level) => (
                        <option key={level.value} value={level.value}>
                            {level.label}
                        </option>
                    ))}
                </Select>
            )}
        </Field>
    );
}

/** Quiet hours, the daily summary and the second alert: one switch each, with its fields below it. */
export function RulesFields({
    form,
    errors,
    onChange,
}: {
    form: RulesForm;
    errors: Record<string, string | undefined>;
    onChange: (changes: Partial<RulesForm>) => void;
}) {
    const title = useId();
    const holdsId = useId();
    const zones = useMemo(() => {
        const known = Intl.supportedValuesOf?.('timeZone') ?? [];
        return [...new Set(['UTC', form.time_zone, ...known])];
        // The list only needs the zone the form opened with.
    }, []);

    return (
        <section aria-labelledby={title} className="flex flex-col gap-2 text-[12.5px]">
            <h3 id={title} className="font-semibold">
                More options
            </h3>
            <Switch
                label="Quiet hours"
                description="Less important messages wait and arrive together when the quiet hours end."
                on={form.quiet}
                onToggle={(quiet) => onChange({ quiet })}
            >
                <div className="grid grid-cols-2 gap-3 sm:max-w-xs">
                    <TimeField
                        label="From"
                        value={form.quiet_from}
                        error={errors.quiet_from}
                        onChange={(quiet_from) => onChange({ quiet_from })}
                    />
                    <TimeField
                        label="Until"
                        value={form.quiet_until}
                        error={errors.quiet_until}
                        onChange={(quiet_until) => onChange({ quiet_until })}
                    />
                </div>
                <label htmlFor={holdsId} className="flex min-h-11 cursor-pointer items-start gap-2.5 py-1.5">
                    <Checkbox
                        id={holdsId}
                        checked={form.quiet_holds_down}
                        onCheckedChange={(quiet_holds_down) => onChange({ quiet_holds_down })}
                        aria-describedby={`${holdsId}-hint`}
                        className="mt-0.5"
                    />
                    <span className="flex min-w-0 flex-col gap-0.5">
                        <span className="font-medium">Hold back “down” messages too</span>
                        <span id={`${holdsId}-hint`} className="leading-snug text-fg-muted">
                            Without this, a site or server that is down is always reported at once.
                        </span>
                    </span>
                </label>
            </Switch>
            <Switch
                label="Daily summary"
                description="One message a day: what is down, outages, deploys and server alerts. A quiet day gets one short line."
                on={form.digest}
                onToggle={(digest) => onChange({ digest })}
            >
                <TimeField
                    label="Send it at"
                    value={form.digest_at}
                    error={errors.digest_at}
                    onChange={(digest_at) => onChange({ digest_at })}
                    className="sm:max-w-[9.25rem]"
                />
            </Switch>
            <Switch
                label="Step in when nobody reacts"
                description="For a second person or room: tells this channel once when a site or server stays down and nobody pressed “I am on it”."
                on={form.escalate}
                onToggle={(escalate) => onChange({ escalate })}
            >
                <Field label="After" error={errors.escalate_after} className="sm:max-w-[9.25rem]">
                    {({ id, describedBy, invalid }) => (
                        <Select
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.escalate_after}
                            onChange={(event) => onChange({ escalate_after: Number(event.target.value) })}
                        >
                            {!waits.some(([value]) => value === form.escalate_after) && (
                                <option value={form.escalate_after}>{waitLabel(form.escalate_after)}</option>
                            )}
                            {waits.map(([value, label]) => (
                                <option key={value} value={value}>
                                    {label}
                                </option>
                            ))}
                        </Select>
                    )}
                </Field>
            </Switch>
            {(form.quiet || form.digest) && (
                <Field
                    label="Time zone"
                    hint="For the times above. Summer time is taken care of."
                    error={errors.time_zone}
                    className="mt-1 max-w-sm"
                >
                    {({ id, describedBy, invalid }) => (
                        <Select
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.time_zone}
                            onChange={(event) => onChange({ time_zone: event.target.value })}
                        >
                            {zones.map((zone) => (
                                <option key={zone} value={zone}>
                                    {zone.replaceAll('_', ' ')}
                                </option>
                            ))}
                        </Select>
                    )}
                </Field>
            )}
        </section>
    );
}

function Switch({
    label,
    description,
    on,
    onToggle,
    children,
}: {
    label: string;
    description: string;
    on: boolean;
    onToggle: (on: boolean) => void;
    children: ReactNode;
}) {
    return (
        <div className="flex flex-col">
            <CheckboxCard label={label} description={description} checked={on} onCheckedChange={onToggle} />
            {on && <div className="flex flex-col gap-2 px-3 pt-3 pb-2 sm:pl-[38px]">{children}</div>}
        </div>
    );
}

function TimeField({
    label,
    value,
    error,
    onChange,
    className,
}: {
    label: string;
    value: string;
    error?: string;
    onChange: (value: string) => void;
    className?: string;
}) {
    return (
        <Field label={label} error={error} className={className}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    type="time"
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    required
                />
            )}
        </Field>
    );
}

/** The channel card's short lines about its settings. Nothing for a channel that hears everything at once. */
export function rulesSummary(channel: Partial<ChannelRuleSettings>): string[] {
    const times = [
        channel.quiet_from &&
            channel.quiet_until &&
            `Quiet ${channel.quiet_from}–${channel.quiet_until}${channel.quiet_holds_down ? ', also when down' : ''}`,
        channel.digest_at && `Summary at ${channel.digest_at}`,
    ].filter((line): line is string => Boolean(line));
    if (times.length > 0) {
        times[times.length - 1] += ` (${(channel.time_zone ?? 'UTC').replaceAll('_', ' ')})`;
    }
    return [
        ...(channel.min_severity === 'warning' ? ['Warnings and problems only'] : []),
        ...(channel.min_severity === 'danger' ? ['Problems only'] : []),
        ...times,
        ...(channel.escalate_after ? [`Steps in after ${waitLabel(channel.escalate_after)}`] : []),
    ];
}

export function LevelNote({ events, level }: { events: EventTypeOption[]; level: MinSeverity }) {
    const silent = events.filter((event) => !reaches(event, level));
    if (silent.length === 0) return null;
    return (
        <p className="text-[12px] leading-normal text-fg-muted">
            Not sent at this level: {silent.map((event) => event.label).join(', ')}.
        </p>
    );
}
