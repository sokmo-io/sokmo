import { router, useForm } from '@inertiajs/react';
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { Hash, Mail, MessageSquare, Plus, Send, Webhook, type LucideIcon } from 'lucide-react';

import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Badge, StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { Spinner } from '@/components/Spinner';
import { SettingsNav } from '@/components/SettingsNav';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { formatDateTime, plural, timeAgo } from '@/lib/format';
import { toneText, type StatusLook } from '@/lib/oyen';
import type {
    ChannelField,
    ChannelLastDelivery,
    ChannelType,
    ChannelTypeOption,
    DeliveryStatus,
    EventTypeOption,
    NotificationChannel,
    NotificationDelivery,
} from '@/types/models';
import type { SettingsNotificationsPageProps } from '@/types/pages';

const BASE = '/settings/notifications';
/** How long the page keeps asking for news after a test is sent. */
const WATCH_MS = 45_000;

const deliveryLook: Record<DeliveryStatus, StatusLook> = {
    pending: { label: 'Sending', tone: 'neutral', icon: 'face-curious' },
    sent: { label: 'Sent', tone: 'ok', icon: 'badge-up' },
    retrying: { label: 'Retrying', tone: 'warn', icon: 'badge-deploying' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
};

const typeIcon: Record<ChannelType, LucideIcon> = {
    webhook: Webhook,
    slack: Hash,
    discord: MessageSquare,
    telegram: Send,
    email: Mail,
};

/** A channel type's line icon in a small bordered square. */
function TypeMark({ type, size = 'md' }: { type: ChannelType; size?: 'sm' | 'md' }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'grid shrink-0 place-items-center rounded-md border border-line bg-subtle text-fg-muted',
                size === 'md' ? 'size-8' : 'size-6',
            )}
        >
            <Icon name={typeIcon[type] ?? Webhook} size={size === 'md' ? 16 : 14} />
        </span>
    );
}

interface FieldMeta {
    label: string;
    hint: string;
    placeholder: string;
    type?: 'url' | 'email' | 'password' | 'text';
}

/** Label, hint and placeholder of each destination field, by channel type where it differs. */
function fieldMeta(field: ChannelField, type: ChannelType): FieldMeta {
    switch (field) {
        case 'url':
            return type === 'slack'
                ? {
                      label: 'Slack webhook URL',
                      hint: 'From an incoming webhook in your Slack app.',
                      placeholder: 'https://hooks.slack.com/services/…',
                      type: 'url',
                  }
                : type === 'discord'
                  ? {
                        label: 'Discord webhook URL',
                        hint: 'Channel settings → Integrations → Webhooks → Copy webhook URL.',
                        placeholder: 'https://discord.com/api/webhooks/…',
                        type: 'url',
                    }
                  : {
                        label: 'Endpoint URL',
                        hint: 'Sokmo POSTs JSON here, signed with X-Sokmo-Signature-256 (HMAC-SHA256). The secret shows once after you add it.',
                        placeholder: 'https://example.com/hooks/sokmo',
                        type: 'url',
                    };
        case 'bot_token':
            return {
                label: 'Bot token',
                hint: 'From @BotFather, like 123456:ABC…',
                placeholder: '123456:ABC-DEF…',
                type: 'password',
            };
        case 'chat_id':
            return {
                label: 'Chat ID',
                hint: 'The chat’s number (like -1001234567890) or its @username. Add the bot to the chat first.',
                placeholder: '-1001234567890',
            };
        case 'email':
            return {
                label: 'Email address',
                hint: 'One inbox. Use a group address for a team.',
                placeholder: 'ops@example.com',
                type: 'email',
            };
    }
}

/** A quick check before the server's, so obvious slips don't cost a round trip. */
function checkField(field: ChannelField, value: string): string | undefined {
    const v = value.trim();
    if (!v) {
        return `Enter the ${fieldMeta(field, 'webhook').label.toLowerCase().replace('endpoint ', '')}.`;
    }
    if (field === 'url' && !/^https?:\/\/\S+$/i.test(v)) {
        return 'Enter the full URL, starting with https://.';
    }
    if (field === 'email' && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v)) {
        return 'Enter an email address, like ops@example.com.';
    }
    return undefined;
}

export default function SettingsNotifications({
    channels,
    event_types,
    deliveries,
    channel_types,
    can_manage,
}: SettingsNotificationsPageProps) {
    const { secret } = useFlash();
    const secretRef = useRef<HTMLHeadingElement>(null);
    const [watchUntil, setWatchUntil] = useState(0);
    const [now, setNow] = useState(() => Date.now());
    const eventLabel = useMemo(() => new Map(event_types.map((event) => [event.value, event.label])), [event_types]);
    const label = (event: string) => (event === 'test' ? 'Test message' : (eventLabel.get(event) ?? event));
    const sending = deliveries.some((delivery) => delivery.status === 'pending');
    const watching = now < watchUntil;

    // Keep asking while a message is on its way, and for a little while after a test.
    useLivePoll(sending || watching, 3000, ['channels', 'deliveries']);

    useEffect(() => {
        if (watchUntil === 0) {
            return;
        }
        const timer = window.setTimeout(() => setNow(Date.now()), Math.max(0, watchUntil - Date.now()) + 50);
        return () => window.clearTimeout(timer);
    }, [watchUntil]);

    useEffect(() => {
        if (secret) {
            secretRef.current?.focus();
        }
    }, [secret]);

    function watch() {
        const until = Date.now() + WATCH_MS;
        setNow(Date.now());
        setWatchUntil(until);
    }

    function focusAddForm() {
        document.getElementById('add-channel-title')?.scrollIntoView({ block: 'start' });
        document.querySelector<HTMLElement>('#add-channel-form input[type="text"]')?.focus();
    }

    return (
        <>
            <PageHeader
                icon="toast-success"
                crumbs={[{ label: 'Settings' }, { label: 'Notifications' }]}
                title="Notifications"
                description="When a site goes down at 3 a.m. or a deploy rolls back, Sokmo tells someone. Pick where alerts go and what each place hears about."
            />
            <SettingsNav />

            {secret && (
                <Card
                    as="section"
                    tone="attention"
                    aria-labelledby="secret-title"
                    className="flex flex-col gap-3 p-4 motion-safe:animate-enter"
                >
                    <div className="flex flex-col gap-1">
                        <h2
                            ref={secretRef}
                            tabIndex={-1}
                            id="secret-title"
                            className="self-start rounded-sm text-base font-semibold outline-offset-2"
                        >
                            Copy the signing secret
                        </h2>
                        <p className="text-sm">
                            It is shown once. Your endpoint uses it to check the{' '}
                            <code className="font-mono text-[13px]">X-Sokmo-Signature-256</code> header of every
                            request.
                        </p>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                        <code className="min-w-0 flex-[1_1_280px] rounded-md border border-code-line bg-code px-3 py-1.5 font-mono text-[13px] break-all text-code-fg">
                            {secret}
                        </code>
                        <CopyButton value={secret} label="Copy secret" />
                    </div>
                </Card>
            )}

            {!can_manage && (
                <Banner tone="info" title="Read only">
                    You can see where alerts go. Only team owners and admins can add, change or test channels.
                </Banner>
            )}

            <section aria-labelledby="channels-title" className="flex min-w-0 flex-col">
                {channels.length === 0 ? (
                    <>
                        <h2 id="channels-title" className="sr-only">
                            Channels
                        </h2>
                        <EmptyState
                            scene="all-up"
                            title="Nobody hears about alerts yet"
                            level="h3"
                            priority
                            action={
                                can_manage ? (
                                    <Button icon={Plus} onClick={focusAddForm}>
                                        Add your first channel
                                    </Button>
                                ) : undefined
                            }
                        >
                            {can_manage
                                ? 'Oyen watches every site all night, but right now only the diary hears about it. Add Slack, Discord, Telegram, an email inbox or your own webhook.'
                                : 'Oyen watches every site all night, but right now only the diary hears about it. Ask a team owner or admin to add a channel.'}
                        </EmptyState>
                    </>
                ) : (
                    <Card>
                        <CardHeader
                            id="channels-title"
                            title="Channels"
                            description={plural(channels.length, 'channel')}
                            actions={
                                can_manage ? (
                                    <Button size="sm" variant="default" icon={Plus} onClick={focusAddForm}>
                                        Add channel
                                    </Button>
                                ) : undefined
                            }
                        />
                        <ul className="flex flex-col divide-y divide-line-muted">
                            {channels.map((channel) => (
                                <ChannelCard
                                    key={channel.id}
                                    channel={channel}
                                    eventTypes={event_types}
                                    types={channel_types}
                                    label={label}
                                    canManage={can_manage}
                                    onTested={watch}
                                />
                            ))}
                        </ul>
                    </Card>
                )}
            </section>

            {can_manage && <AddChannel types={channel_types} eventTypes={event_types} />}

            <Deliveries deliveries={deliveries} label={label} />
        </>
    );
}

// --------------------------------------------------------------- channel card

interface ChannelCardProps {
    channel: NotificationChannel;
    eventTypes: EventTypeOption[];
    types: ChannelTypeOption[];
    label: (event: string) => string;
    canManage: boolean;
    onTested: () => void;
}

function ChannelCard({ channel, eventTypes, types, label, canManage, onTested }: ChannelCardProps) {
    const [editing, setEditing] = useState(false);
    const [busy, setBusy] = useState<'test' | 'delete' | 'rotate' | null>(null);
    const [error, setError] = useState<string | null>(null);
    /** The last delivery's id when a test was asked for; a newer test delivery is its answer. */
    const [testFrom, setTestFrom] = useState<number | null | undefined>(undefined);
    const typeLabel = types.find((type) => type.value === channel.type)?.label ?? channel.type;
    const last = channel.last_delivery;
    const testAnswer = testFrom !== undefined && last && last.event === 'test' && last.id !== testFrom ? last : null;
    const testWaiting = testFrom !== undefined && !testAnswer;

    function request(kind: 'test' | 'delete' | 'rotate') {
        const options = {
            preserveScroll: true,
            onStart: () => {
                setBusy(kind);
                setError(null);
            },
            onError: (errors: Record<string, string>) =>
                setError(Object.values(errors)[0] ?? 'That didn’t work. Try again.'),
            onFinish: () => setBusy(null),
        };
        if (kind === 'test') {
            const before = last?.id ?? null;
            router.post(
                `${BASE}/channels/${channel.id}/test`,
                {},
                {
                    ...options,
                    onSuccess: () => {
                        setTestFrom(before);
                        onTested();
                    },
                },
            );
        } else if (kind === 'delete') {
            router.delete(`${BASE}/channels/${channel.id}`, options);
        } else {
            router.patch(`${BASE}/channels/${channel.id}`, { rotate_secret: true }, options);
        }
    }

    const shownEvents = channel.events.map(label);

    return (
        <li className="flex flex-col gap-3 px-4 py-4" aria-labelledby={`channel-${channel.id}`}>
            <div className="flex flex-wrap items-start gap-x-3 gap-y-3">
                <TypeMark type={channel.type} />
                <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                        <h3
                            id={`channel-${channel.id}`}
                            className="min-w-0 text-sm font-semibold [overflow-wrap:anywhere]"
                        >
                            {channel.name}
                        </h3>
                        <Badge>{typeLabel}</Badge>
                    </div>
                    <span className="font-mono text-xs text-fg-muted [overflow-wrap:anywhere]">{channel.target}</span>
                </div>
                {canManage && (
                    <div className="flex flex-wrap gap-2 max-sm:order-last max-sm:w-full">
                        <Button
                            variant="default"
                            icon={Send}
                            onClick={() => request('test')}
                            loading={busy === 'test'}
                            loadingText="Sending…"
                            disabled={busy !== null && busy !== 'test'}
                        >
                            Send test
                        </Button>
                        <Button
                            variant="default"
                            onClick={() => setEditing((open) => !open)}
                            aria-expanded={editing}
                            aria-controls={`channel-edit-${channel.id}`}
                        >
                            {editing ? 'Close' : 'Edit'}
                        </Button>
                        {channel.type === 'webhook' && (
                            <ConfirmButton
                                question={`Give “${channel.name}” a new signing secret?`}
                                description="The old secret stops working at once: your endpoint rejects Sokmo’s requests until you paste the new one there. The new secret is shown once."
                                confirmLabel="Make a new secret"
                                busyLabel="Rotating…"
                                dialogIcon="ssh-key"
                                onConfirm={() => request('rotate')}
                                busy={busy === 'rotate'}
                                disabled={busy !== null && busy !== 'rotate'}
                                srLabel={`for “${channel.name}”`}
                            >
                                New secret
                            </ConfirmButton>
                        )}
                        <ConfirmButton
                            question={`Delete “${channel.name}”?`}
                            description={`Alerts stop going to ${channel.target} at once. You can add it again any time.`}
                            confirmLabel="Delete channel"
                            busyLabel="Deleting…"
                            variant="danger"
                            onConfirm={() => request('delete')}
                            busy={busy === 'delete'}
                            disabled={busy !== null && busy !== 'delete'}
                            srLabel={`“${channel.name}”`}
                        >
                            Delete
                        </ConfirmButton>
                    </div>
                )}
            </div>

            <div className="flex flex-col gap-1.5 sm:pl-11">
                <span className="text-xs text-fg-muted">
                    Hears about {shownEvents.length} of {eventTypes.length}
                </span>
                {shownEvents.length > 0 ? (
                    <ul className="flex flex-wrap gap-1" aria-label={`Events ${channel.name} hears about`}>
                        {shownEvents.map((name) => (
                            <li key={name}>
                                <Badge>{name}</Badge>
                            </li>
                        ))}
                    </ul>
                ) : (
                    <p className="text-xs text-fg-muted">Nothing yet.</p>
                )}
            </div>

            <div aria-live="polite" className="flex flex-col gap-1 sm:pl-11">
                {testWaiting ? (
                    <p className="flex items-center gap-2 text-[13px] text-fg-muted">
                        <Spinner size={14} /> Test sent to the queue. Waiting for {typeLabel} to answer…
                    </p>
                ) : testAnswer ? (
                    <DeliveryLine delivery={testAnswer} label={label} prefix="Test" />
                ) : last ? (
                    <DeliveryLine delivery={last} label={label} prefix="Last" />
                ) : (
                    <p className="text-xs text-fg-muted">Nothing sent here yet.</p>
                )}
            </div>

            <FormAlert messages={[error]} className="sm:ml-11" />

            {canManage && editing && (
                <EditChannel
                    channel={channel}
                    fields={types.find((type) => type.value === channel.type)?.fields ?? []}
                    eventTypes={eventTypes}
                    onDone={() => setEditing(false)}
                />
            )}
        </li>
    );
}

function DeliveryLine({
    delivery,
    label,
    prefix,
}: {
    delivery: ChannelLastDelivery;
    label: (event: string) => string;
    prefix: string;
}) {
    const look = deliveryLook[delivery.status] ?? deliveryLook.pending;
    return (
        <>
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-fg-muted">
                <span>{prefix}:</span>
                <StatusBadge look={look} />
                <span className="text-fg">{label(delivery.event)}</span>
                <span aria-hidden="true">·</span>
                <time dateTime={delivery.created_at}>{timeAgo(delivery.created_at)}</time>
                {delivery.response_code ? <span className="font-mono">HTTP {delivery.response_code}</span> : null}
                {delivery.attempts > 1 && <span>{plural(delivery.attempts, 'try', 'tries')}</span>}
            </p>
            {delivery.error && delivery.status !== 'sent' && (
                <p className="font-mono text-xs text-danger-fg [overflow-wrap:anywhere]">{delivery.error}</p>
            )}
        </>
    );
}

// -------------------------------------------------------------- event picker

interface EventPickerProps {
    eventTypes: EventTypeOption[];
    value: string[];
    onChange: (events: string[]) => void;
    error?: string;
    legend: ReactNode;
}

/** Checkbox cards for the events a channel hears about, each with what it means. */
function EventPicker({ eventTypes, value, onChange, error, legend }: EventPickerProps) {
    const id = useId();
    const toggle = (event: string, on: boolean) =>
        onChange(
            on
                ? eventTypes.map((e) => e.value).filter((v) => v === event || value.includes(v))
                : value.filter((v) => v !== event),
        );
    const defaults = eventTypes.filter((event) => event.default).map((event) => event.value);
    const linkClass = 'h-7 rounded-md px-2 text-xs font-medium text-accent-fg hover:bg-hover pointer-coarse:h-9';

    return (
        <fieldset className="flex flex-col gap-2" aria-describedby={error ? `${id}-error` : undefined}>
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                <legend className="text-sm font-semibold">{legend}</legend>
                <span className="flex gap-1">
                    <button
                        type="button"
                        className={linkClass}
                        onClick={() => onChange(eventTypes.map((e) => e.value))}
                    >
                        All
                    </button>
                    <button type="button" className={linkClass} onClick={() => onChange(defaults)}>
                        Defaults
                    </button>
                </span>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-[repeat(auto-fill,minmax(230px,1fr))]">
                {eventTypes.map((event) => (
                    <label
                        key={event.value}
                        className="flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line bg-canvas px-3 py-2 transition-colors duration-100 hover:bg-subtle has-checked:border-accent-line has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent-fg"
                    >
                        <input
                            type="checkbox"
                            checked={value.includes(event.value)}
                            onChange={(e) => toggle(event.value, e.target.checked)}
                            aria-invalid={Boolean(error) || undefined}
                            className="mt-0.5 size-4 shrink-0 accent-accent focus-visible:outline-none"
                        />
                        <span className="flex min-w-0 flex-col gap-0.5">
                            <span className="text-sm font-medium">{event.label}</span>
                            <span className="text-xs leading-snug text-fg-muted">{event.description}</span>
                        </span>
                    </label>
                ))}
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}

/** `events` or `events.2`: the first message about the event list. */
function eventsError(errors: Record<string, string | undefined>): string | undefined {
    return errors.events ?? Object.entries(errors).find(([key]) => key.startsWith('events.'))?.[1];
}

// --------------------------------------------------------------- add channel

interface ChannelFormData {
    type: ChannelType;
    name: string;
    events: string[];
    url: string;
    bot_token: string;
    chat_id: string;
    email: string;
}

function AddChannel({ types, eventTypes }: { types: ChannelTypeOption[]; eventTypes: EventTypeOption[] }) {
    const defaults = eventTypes.filter((event) => event.default).map((event) => event.value);
    const form = useForm<ChannelFormData>({
        type: types[0]?.value ?? 'webhook',
        name: '',
        events: defaults,
        url: '',
        bot_token: '',
        chat_id: '',
        email: '',
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const fields = types.find((type) => type.value === form.data.type)?.fields ?? [];

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems: Record<string, string> = {};
        if (!form.data.name.trim()) {
            problems.name = 'Give the channel a name, like “#ops on Slack” or “On-call email”.';
        }
        if (form.data.events.length === 0) {
            problems.events = 'Pick at least one event, or there is nothing to send here.';
        }
        for (const field of fields) {
            const message = checkField(field, form.data[field]);
            if (message) {
                problems[field] = message;
            }
        }
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Partial<Record<keyof ChannelFormData, string>>);
            focusError();
            return;
        }
        form.transform((data) => ({
            type: data.type,
            name: data.name.trim(),
            events: data.events,
            ...Object.fromEntries(fields.map((field) => [field, data[field].trim()])),
        }));
        form.post(`${BASE}/channels`, {
            preserveScroll: true,
            onSuccess: () => form.reset('name', 'url', 'bot_token', 'chat_id', 'email', 'events'),
            onError: focusError,
        });
    }

    return (
        <Card as="section" aria-labelledby="add-channel-title" className="scroll-mt-20">
            <CardHeader id="add-channel-title" title="Add a channel" />
            <form
                id="add-channel-form"
                ref={formRef}
                onSubmit={submit}
                noValidate
                className="flex max-w-3xl flex-col gap-5 p-4"
            >
                <fieldset className="flex flex-col gap-1.5">
                    <legend className="mb-1.5 text-sm font-semibold">Where to</legend>
                    <div className="flex flex-wrap gap-2">
                        {types.map((type) => (
                            <label
                                key={type.value}
                                className="flex h-8 cursor-pointer items-center gap-2 rounded-md border border-line bg-canvas px-3 text-sm text-fg-muted transition-colors duration-100 hover:bg-subtle hover:text-fg has-checked:border-accent has-checked:bg-accent-muted has-checked:font-medium has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent-fg pointer-coarse:h-10"
                            >
                                <input
                                    type="radio"
                                    name="channel-type"
                                    value={type.value}
                                    checked={form.data.type === type.value}
                                    onChange={() => {
                                        form.setData('type', type.value);
                                        form.clearErrors('url', 'bot_token', 'chat_id', 'email', 'type');
                                    }}
                                    className="sr-only"
                                />
                                <Icon name={typeIcon[type.value] ?? Webhook} size={16} />
                                {type.label}
                            </label>
                        ))}
                    </div>
                    {errors.type && <ValidationMessage>{errors.type}</ValidationMessage>}
                </fieldset>

                <Field label="Name" hint="So you can tell channels apart." error={errors.name}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            type="text"
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.name}
                            maxLength={60}
                            onChange={(event) => {
                                form.setData('name', event.target.value);
                                if (errors.name && event.target.value.trim()) {
                                    form.clearErrors('name');
                                }
                            }}
                            placeholder={form.data.type === 'email' ? 'On-call inbox' : '#ops'}
                            autoComplete="off"
                            required
                        />
                    )}
                </Field>

                {fields.map((field) => (
                    <DestinationField
                        key={`${form.data.type}-${field}`}
                        field={field}
                        type={form.data.type}
                        value={form.data[field]}
                        error={errors[field]}
                        onChange={(value) => {
                            form.setData(field, value);
                            if (errors[field]) {
                                form.clearErrors(field);
                            }
                        }}
                    />
                ))}

                <EventPicker
                    legend="What it hears about"
                    eventTypes={eventTypes}
                    value={form.data.events}
                    onChange={(events) => {
                        form.setData('events', events);
                        if (events.length > 0) {
                            form.clearErrors('events');
                        }
                    }}
                    error={eventsError(errors)}
                />

                <div className="border-t border-line-muted pt-4">
                    <Button type="submit" loading={form.processing} loadingText="Adding…">
                        Add channel
                    </Button>
                </div>
            </form>
        </Card>
    );
}

function DestinationField({
    field,
    type,
    value,
    error,
    onChange,
    keepHint,
}: {
    field: ChannelField;
    type: ChannelType;
    value: string;
    error?: string;
    onChange: (value: string) => void;
    /** On the edit form: what happens when the field stays empty. */
    keepHint?: string;
}) {
    const meta = fieldMeta(field, type);
    return (
        <Field label={meta.label} hint={keepHint ?? meta.hint} error={error}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    mono
                    type={meta.type ?? 'text'}
                    inputMode={meta.type === 'url' ? 'url' : meta.type === 'email' ? 'email' : undefined}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    placeholder={meta.placeholder}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                />
            )}
        </Field>
    );
}

// -------------------------------------------------------------- edit channel

interface EditFormData {
    name: string;
    events: string[];
    url: string;
    bot_token: string;
    chat_id: string;
    email: string;
}

function EditChannel({
    channel,
    fields,
    eventTypes,
    onDone,
}: {
    channel: NotificationChannel;
    fields: ChannelField[];
    eventTypes: EventTypeOption[];
    onDone: () => void;
}) {
    const form = useForm<EditFormData>({
        name: channel.name,
        events: channel.events,
        url: '',
        bot_token: '',
        chat_id: '',
        email: '',
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems: Record<string, string> = {};
        if (!form.data.name.trim()) {
            problems.name = 'Give the channel a name.';
        }
        if (form.data.events.length === 0) {
            problems.events = 'Pick at least one event. To silence the channel, delete it.';
        }
        // Only the destination fields that were filled in change; the rest stay as they are.
        const changed = fields.filter((field) => form.data[field].trim() !== '');
        for (const field of changed) {
            const message = checkField(field, form.data[field]);
            if (message) {
                problems[field] = message;
            }
        }
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Partial<Record<keyof EditFormData, string>>);
            focusError();
            return;
        }
        form.transform((data) => ({
            name: data.name.trim(),
            events: data.events,
            ...Object.fromEntries(changed.map((field) => [field, data[field].trim()])),
        }));
        form.patch(`${BASE}/channels/${channel.id}`, {
            preserveScroll: true,
            onSuccess: onDone,
            onError: focusError,
        });
    }

    return (
        <form
            id={`channel-edit-${channel.id}`}
            ref={formRef}
            onSubmit={submit}
            noValidate
            className="flex flex-col gap-4 rounded-md border border-line bg-subtle p-4 sm:ml-11"
        >
            <Field label="Name" error={errors.name}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.name}
                        maxLength={60}
                        onChange={(event) => form.setData('name', event.target.value)}
                        autoComplete="off"
                    />
                )}
            </Field>
            {fields.map((field) => (
                <DestinationField
                    key={field}
                    field={field}
                    type={channel.type}
                    value={form.data[field]}
                    error={errors[field]}
                    onChange={(value) => form.setData(field, value)}
                    keepHint={`Leave it empty to keep the current one (${channel.target}).`}
                />
            ))}
            <EventPicker
                legend="What it hears about"
                eventTypes={eventTypes}
                value={form.data.events}
                onChange={(events) => form.setData('events', events)}
                error={eventsError(errors)}
            />
            <div className="flex flex-wrap gap-2">
                <Button type="submit" loading={form.processing} loadingText="Saving…" disabled={!form.isDirty}>
                    Save changes
                </Button>
                <Button variant="default" onClick={onDone} disabled={form.processing}>
                    Cancel
                </Button>
            </div>
        </form>
    );
}

// ---------------------------------------------------------------- deliveries

function Deliveries({ deliveries, label }: { deliveries: NotificationDelivery[]; label: (event: string) => string }) {
    return (
        <Card as="section" aria-labelledby="deliveries-title">
            <CardHeader
                id="deliveries-title"
                title="Recent deliveries"
                description={deliveries.length > 0 ? `The last ${plural(deliveries.length, 'message')}` : undefined}
            />
            {deliveries.length === 0 ? (
                <p className="px-4 py-6 text-sm text-fg-muted">
                    Nothing sent yet. Every alert and test shows here, newest first, with how the other end answered.
                </p>
            ) : (
                <ul className="flex flex-col divide-y divide-line-muted">
                    {deliveries.map((delivery) => {
                        const look = deliveryLook[delivery.status] ?? deliveryLook.pending;
                        const when = delivery.sent_at ?? delivery.created_at;
                        return (
                            <li
                                key={delivery.id}
                                className="grid grid-cols-[auto_minmax(0,1fr)] items-start gap-x-3 gap-y-1.5 px-4 py-3 sm:grid-cols-[auto_minmax(0,1fr)_auto]"
                            >
                                <Icon name={look.icon} size={16} className={cn('mt-0.5', toneText[look.tone])} />
                                <span className="flex min-w-0 flex-col gap-0.5">
                                    <span className="text-sm font-medium [overflow-wrap:anywhere]">
                                        {delivery.title}
                                    </span>
                                    <span className="flex flex-wrap items-center gap-x-1.5 text-xs text-fg-muted">
                                        <Icon name={typeIcon[delivery.channel_type] ?? Webhook} size={12} />
                                        <span className="font-medium text-fg [overflow-wrap:anywhere]">
                                            {delivery.channel_name}
                                        </span>
                                        <span aria-hidden="true">·</span>
                                        <span>{label(delivery.event)}</span>
                                        <span aria-hidden="true">·</span>
                                        <time dateTime={when} title={formatDateTime(when)}>
                                            {timeAgo(when)}
                                        </time>
                                    </span>
                                    {delivery.error && delivery.status !== 'sent' && (
                                        <span className="font-mono text-xs text-danger-fg [overflow-wrap:anywhere]">
                                            {delivery.error}
                                        </span>
                                    )}
                                </span>
                                <span className="col-start-2 flex flex-wrap items-center gap-x-3 gap-y-1 sm:col-start-3 sm:flex-col sm:items-end sm:gap-1">
                                    <StatusBadge look={look} />
                                    <span
                                        className={cn(
                                            'font-mono text-xs text-fg-muted',
                                            !delivery.response_code && delivery.attempts <= 1 && 'sr-only',
                                        )}
                                    >
                                        {[
                                            delivery.response_code ? `HTTP ${delivery.response_code}` : null,
                                            delivery.attempts > 1 ? plural(delivery.attempts, 'try', 'tries') : null,
                                        ]
                                            .filter(Boolean)
                                            .join(' · ') || '1 try'}
                                    </span>
                                </span>
                            </li>
                        );
                    })}
                </ul>
            )}
        </Card>
    );
}
