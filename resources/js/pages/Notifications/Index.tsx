import { FormLayout, Context } from '@/layouts/FormLayout';
import { Checkbox } from '@/components/Checkbox';
import { ActionBar } from '@/components/ActionBar';
import type { Tone } from '@/lib/status';
import { router, useForm } from '@inertiajs/react';
import {
    useEffect,
    useId,
    useMemo,
    useRef,
    useState,
    type FormEvent,
    type ReactNode,
    type ComponentPropsWithRef,
} from 'react';

import { PasswordInput } from '@/components/PasswordInput';
import {
    Check,
    Hash,
    Mail,
    MessageSquare,
    Pencil,
    Plus,
    Send,
    Trash,
    Webhook,
    type GlyphComponent,
} from '@/components/icons';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { NextStep } from '@/components/FirstRun';
import { Icon } from '@/components/Icon';
import { Menu, type MenuItem } from '@/components/Menu';
import { PageHeader } from '@/components/PageHeader';
import { Fact, Facts, PhoneList, PhoneRow } from '@/components/Phone';
import { Spinner } from '@/components/Spinner';
import { Time } from '@/components/Time';
import {
    LevelField,
    LevelNote,
    RulesFields,
    rulesForm,
    rulesPayload,
    rulesProblems,
    rulesSummary,
    type RulesForm,
} from '@/components/notifications/ChannelRules';
import { NoMailServer } from '@/components/notifications/NoMailServer';
import { DownNow } from '@/components/notifications/Outages';
import { SignOfLife } from '@/components/notifications/SignOfLife';
import { StatusPill } from '@/components/Badge';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useLivePoll } from '@/hooks/useLivePoll';
import { usePermissions } from '@/hooks/usePermissions';
import { useShownBusy } from '@/hooks/useShownBusy';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type {
    ChannelField,
    ChannelLastDelivery,
    ChannelType,
    ChannelTypeOption,
    DeliveryStatus,
    EventTypeOption,
    MinSeverity,
    NotificationChannel,
    NotificationDelivery,
} from '@/types/models';
import type { NotificationsIndexPageProps } from '@/types/pages';

const about = 'Choose where the team receives alerts about servers, sites and deploys.';

const BASE = '/notifications';
/** How long the page keeps asking for news after a test is sent. */
const WATCH_MS = 45_000;

const deliveryLook: Record<DeliveryStatus, { label: string; tone: Tone }> = {
    pending: { label: 'Sending', tone: 'info' },
    sent: { label: 'Sent', tone: 'ok' },
    retrying: { label: 'Retrying', tone: 'warn' },
    failed: { label: 'Failed', tone: 'bad' },
    held: { label: 'Waits: quiet hours', tone: 'neutral' },
    grouped: { label: 'Grouped into one', tone: 'neutral' },
};

/** Messages no channel subscribes to: they follow from its settings or a button. */
const extraEvents: Record<string, string> = {
    test: 'Test message',
    still_down: 'Still down',
    daily_digest: 'Daily summary',
    quiet_hours: 'After quiet hours',
};

const typeIcon: Record<ChannelType, GlyphComponent> = {
    webhook: Webhook,
    slack: Hash,
    discord: MessageSquare,
    telegram: Send,
    email: Mail,
};

/** A channel type's glyph (it says where the alert goes) on E's 28px tile; red when its last message failed. */
function TypeMark({ type, size = 'md', bad = false }: { type: ChannelType; size?: 'sm' | 'md'; bad?: boolean }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'grid shrink-0 place-items-center rounded-md border',
                size === 'md' ? 'size-7' : 'size-6',
                bad ? 'border-transparent bg-danger-muted text-danger-fg' : 'border-line bg-raised text-fg-2',
            )}
        >
            <Icon name={typeIcon[type] ?? Webhook} size={14} />
        </span>
    );
}

interface FieldMeta {
    label: string;
    hint: string;
    placeholder: string;
    type?: 'url' | 'email';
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

export default function NotificationsIndex({
    channels,
    event_types,
    deliveries,
    channel_types,
    can_manage,
    outages = [],
    heartbeat,
    mail_ready = true,
}: NotificationsIndexPageProps) {
    const unreached = mail_ready ? 0 : channels.filter((channel) => channel.type === 'email').length;
    const { deploy: canReact } = usePermissions();
    const roomy = useRoomy();
    const { secret: flashedSecret } = useFlash();
    const [secret, setSecret] = useState(flashedSecret);
    useEffect(() => {
        if (flashedSecret) setSecret(flashedSecret);
    }, [flashedSecret]);
    const secretRef = useRef<HTMLHeadingElement>(null);
    const [watchUntil, setWatchUntil] = useState(0);
    const [now, setNow] = useState(() => Date.now());
    const eventLabel = useMemo(() => new Map(event_types.map((event) => [event.value, event.label])), [event_types]);
    const label = (event: string) => extraEvents[event] ?? eventLabel.get(event) ?? event;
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

    const [adding, setAdding] = useState(false);
    /** Bumped on each "Add channel" click, so the open form scrolls into view and takes focus again. */
    const [addSignal, setAddSignal] = useState(0);

    function openAddForm() {
        setAdding(true);
        setAddSignal((n) => n + 1);
    }

    // `/notifications#add-channel-title` (the ⌘K action) opens the form, on load or on a later visit.
    useEffect(() => {
        if (!can_manage) {
            return;
        }
        const check = () => {
            if (window.location.hash === '#add-channel-title') {
                openAddForm();
                // Drop the hash once used, so a later poll or reload doesn't pull focus back to the form.
                window.history.replaceState(
                    window.history.state,
                    '',
                    window.location.pathname + window.location.search,
                );
            }
        };
        check();
        window.addEventListener('hashchange', check);
        const stop = router.on('navigate', check);
        return () => {
            window.removeEventListener('hashchange', check);
            stop();
        };
    }, [can_manage]);

    return (
        <>
            <PageHeader title="Notifications" description={roomy && about} />
            <FormLayout
                aside={
                    (channels.length > 0 || heartbeat) && (
                        <>
                            {channels.length > 0 && (
                                <Context
                                    icon="bell"
                                    title="Alert routing"
                                    fold={`${plural(channels.length, 'channel')} configured`}
                                >
                                    {!roomy && <p>{about}</p>}
                                    <p>{plural(channels.length, 'channel')} configured for this team.</p>
                                    <p>
                                        Choose events for each destination. Send a test after changing a channel and
                                        check recent deliveries for errors.
                                    </p>
                                </Context>
                            )}
                            {heartbeat && <SignOfLife heartbeat={heartbeat} />}
                        </>
                    )
                }
            >
                {secret && (
                    <Card
                        as="section"
                        tone="attention"
                        aria-labelledby="secret-title"
                        className="flex flex-col gap-3 px-4 py-3.5 ui-enter"
                    >
                        <div className="flex flex-col gap-0.5">
                            <h2
                                ref={secretRef}
                                tabIndex={-1}
                                id="secret-title"
                                className="self-start rounded-sm text-answer outline-offset-2"
                            >
                                Copy the signing secret
                            </h2>
                            <p className="text-[12.5px] text-fg-2">
                                It is shown once. Your endpoint uses it to check the{' '}
                                <code className="font-mono text-[12px] text-fg">X-Sokmo-Signature-256</code> header of
                                every request.
                            </p>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                            <code className="min-w-0 flex-[1_1_280px] rounded-md border border-line bg-panel px-3 py-[7px] font-mono text-[12px] leading-[18px] break-all text-fg">
                                {secret}
                            </code>
                            <CopyButton value={secret} label="Copy secret" />
                            <Button size="sm" onClick={() => setSecret(null)}>
                                I have copied it
                            </Button>
                        </div>
                    </Card>
                )}

                <NextStep after="notifications" />
                {!can_manage && (
                    <Banner folded tone="info" title="Read only">
                        You can see where alerts go. Only team owners and admins can add, change or test channels.
                    </Banner>
                )}

                {outages.length > 0 && <DownNow outages={outages} canReact={canReact} />}

                <section aria-labelledby="channels-title" className="flex min-w-0 flex-col">
                    {channels.length === 0 ? (
                        <>
                            <h2 id="channels-title" className="sr-only">
                                Channels
                            </h2>
                            <EmptyState
                                art="notifications"
                                title="No notification channels"
                                level="h3"
                                guide={can_manage && 'alerts'}
                                action={
                                    can_manage && !adding ? (
                                        <EmptyStateAction id="add-channel-open" onClick={openAddForm}>
                                            Add your first channel
                                        </EmptyStateAction>
                                    ) : undefined
                                }
                            >
                                {can_manage
                                    ? 'Choose where to send alerts outside the diary.'
                                    : 'Ask an owner or admin to send diary alerts to a channel.'}
                            </EmptyState>
                        </>
                    ) : (
                        <Card>
                            <CardHeader
                                id="channels-title"
                                title="Channels"
                                icon="bell"
                                description={plural(channels.length, 'channel')}
                                actions={
                                    can_manage ? (
                                        <Button
                                            size="sm"
                                            variant="default"
                                            icon={Plus}
                                            id="add-channel-open"
                                            onClick={openAddForm}
                                            aria-expanded={adding}
                                            aria-controls="add-channel-form"
                                        >
                                            Add channel
                                        </Button>
                                    ) : undefined
                                }
                            />
                            {unreached > 0 && (
                                <div className="px-4 pb-2">
                                    <NoMailServer>
                                        {unreached === channels.length
                                            ? 'No alert reaches anyone until it has one.'
                                            : `${plural(unreached, 'email channel gets', 'email channels get')} nothing until it has one.`}
                                    </NoMailServer>
                                </div>
                            )}
                            <ul
                                className={
                                    roomy
                                        ? 'flex flex-col px-2 pb-2'
                                        : 'divide-y divide-line-muted border-t border-line'
                                }
                            >
                                {channels.map((channel) => (
                                    <ChannelCard
                                        key={channel.id}
                                        channel={channel}
                                        eventTypes={event_types}
                                        types={channel_types}
                                        label={label}
                                        canManage={can_manage}
                                        mailReady={mail_ready}
                                        deliveries={deliveries}
                                        watching={watching}
                                        onTested={watch}
                                    />
                                ))}
                            </ul>
                        </Card>
                    )}
                </section>

                {can_manage && adding && (
                    <AddChannel
                        types={channel_types}
                        eventTypes={event_types}
                        signal={addSignal}
                        mailReady={mail_ready}
                        onClose={() => {
                            setAdding(false);
                            // The form is gone; put focus back on what opened it.
                            window.requestAnimationFrame(() => document.getElementById('add-channel-open')?.focus());
                        }}
                    />
                )}

                {/* Nothing can have been delivered before there is a channel. */}
                {(channels.length > 0 || deliveries.length > 0) && <Deliveries deliveries={deliveries} label={label} />}
            </FormLayout>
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
    mailReady: boolean;
    deliveries: NotificationDelivery[];
    /** The page still asks how a test went. */
    watching: boolean;
    onTested: () => void;
}

function ChannelCard({
    channel,
    eventTypes,
    types,
    label,
    canManage,
    mailReady,
    deliveries,
    watching,
    onTested,
}: ChannelCardProps) {
    const unreached = channel.type === 'email' && !mailReady;
    const roomy = useRoomy();
    const [open, setOpen] = useState(false);
    const [editing, setEditing] = useState(false);
    const [busy, setBusy] = useState<'test' | 'delete' | 'rotate' | null>(null);
    const [error, setError] = useState<string | null>(null);
    /** The last delivery's id when a test was asked for; the first test after it is its answer. */
    const [testFrom, setTestFrom] = useState<number | null | undefined>(undefined);
    const typeLabel = types.find((type) => type.value === channel.type)?.label ?? channel.type;
    const last = channel.last_delivery;
    // Another alert can go out right after the test, so the newest delivery is not always the answer.
    const testAnswer =
        testFrom === undefined
            ? undefined
            : deliveries
                  .filter((one) => one.channel_id === channel.id && one.event === 'test' && one.id > (testFrom ?? 0))
                  .at(-1);
    const testWaiting = useShownBusy(testFrom !== undefined && !testAnswer && watching);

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
    const hearsAll = shownEvents.length === eventTypes.length && eventTypes.length > 0;
    const rules = rulesSummary(channel);
    const [asking, setAsking] = useState<'delete' | 'rotate' | null>(null);
    const locked = busy !== null;
    const menuItems: MenuItem[] = [
        {
            label: editing ? 'Close the editor' : 'Edit',
            icon: Pencil,
            onSelect: () => setEditing((open) => !open),
            disabled: locked,
        },
        ...(channel.type === 'webhook'
            ? [
                  {
                      label: 'New secret',
                      icon: 'token' as const,
                      detail: 'The old one stops working at once',
                      onSelect: () => setAsking('rotate'),
                      disabled: locked,
                  },
              ]
            : []),
        {
            label: 'Delete',
            icon: Trash,
            onSelect: () => setAsking('delete'),
            danger: true,
            disabled: locked,
        },
    ];

    /** True once the open question's request went out. */
    const sent = useRef(false);

    // The question stays open while its request runs, then closes.
    useEffect(() => {
        if (asking && busy === null && sent.current) {
            sent.current = false;
            setAsking(null);
        }
    }, [busy, asking]);

    const hears = (
        <div className="flex flex-col gap-1.5 sm:pl-10">
            <span className="lbl" title={hearsAll ? shownEvents.join(', ') : undefined}>
                {hearsAll
                    ? `Hears about every event (${eventTypes.length})`
                    : `Hears about ${shownEvents.length} of ${eventTypes.length}`}
            </span>
            {hearsAll ? null : shownEvents.length > 0 ? (
                <ul className="flex flex-wrap gap-1" aria-label={`Events ${channel.name} hears about`}>
                    {shownEvents.map((name) => (
                        <li
                            key={name}
                            className="inline-flex h-[20px] items-center rounded-[3px] border border-line-strong/70 px-1.5 text-[11px] text-fg-2"
                        >
                            {name}
                        </li>
                    ))}
                </ul>
            ) : (
                <p className="text-[11.5px] text-fg-muted">
                    {rules.length > 0 ? 'No single events, only what is set below.' : 'Nothing yet.'}
                </p>
            )}
            {rules.length > 0 && <p className="text-[12px] leading-normal text-fg-2">{rules.join(' · ')}</p>}
        </div>
    );
    const outcome = (
        <div aria-live="polite" className="flex flex-col gap-1 sm:pl-10">
            {testWaiting ? (
                <p className="flex min-h-[22px] items-center gap-2 text-[12px] text-info-fg">
                    <Spinner size={14} /> The test is on its way. Waiting for {typeLabel} to answer…
                </p>
            ) : testAnswer ? (
                <DeliveryLine delivery={testAnswer} label={label} prefix="Test" />
            ) : testFrom !== undefined ? (
                <p className="text-[12px] text-fg-muted">
                    No word about the test yet. Look at Recent deliveries in a minute, or send another one.
                </p>
            ) : last ? (
                <DeliveryLine delivery={last} label={label} prefix="Last" />
            ) : (
                <p className="font-mono text-[11px] text-fg-subtle">nothing sent here yet</p>
            )}
        </div>
    );
    const problem = <FormAlert messages={[error]} className="sm:ml-10" />;
    const editor = canManage && editing && (
        <EditChannel
            channel={channel}
            fields={types.find((type) => type.value === channel.type)?.fields ?? []}
            eventTypes={eventTypes}
            unreached={unreached}
            onDone={() => setEditing(false)}
        />
    );
    const question = canManage && (
        <Dialog
            open={asking !== null}
            onClose={() => setAsking(null)}
            locked={busy !== null}
            title={asking === 'rotate' ? `Give “${channel.name}” a new signing secret?` : `Delete “${channel.name}”?`}
            description={
                asking === 'rotate'
                    ? 'The old secret stops working at once: your endpoint rejects Sokmo’s requests until you paste the new one there. The new secret is shown once.'
                    : `Alerts stop going to ${channel.target} at once. You can add it again any time.`
            }
        >
            <ActionBar cancel={() => setAsking(null)} busy={busy !== null} focusCancel>
                <Button
                    variant="destructive"
                    loading={busy !== null}
                    loadingText={asking === 'rotate' ? 'Rotating' : 'Deleting'}
                    onClick={() => {
                        if (asking) {
                            sent.current = true;
                            request(asking);
                        }
                    }}
                >
                    {asking === 'rotate' ? 'Make a new secret' : 'Delete channel'}
                </Button>
            </ActionBar>
        </Dialog>
    );
    if (!roomy) {
        const look = last && (deliveryLook[last.status] ?? deliveryLook.pending);
        return (
            <li>
                <PhoneRow
                    lead={<TypeMark type={channel.type} bad={last?.status === 'failed'} />}
                    title={channel.name}
                    end={typeLabel}
                    line={unreached ? <span className="text-attention-fg">needs a mail server</span> : channel.target}
                    lineEnd={look && <StatusPill tone={look.tone}>{look.label}</StatusPill>}
                    onClick={() => setOpen(true)}
                />
                <Dialog
                    open={open}
                    onClose={() => {
                        setOpen(false);
                        setEditing(false);
                    }}
                    title={channel.name}
                    description={`${typeLabel} · ${channel.target}`}
                    closeButton
                >
                    {editor || (
                        <>
                            {unreached && (
                                <p className="text-[13px] text-attention-fg">This channel needs a mail server.</p>
                            )}
                            {hears}
                            {outcome}
                            {problem}
                            {canManage && (
                                <div className="flex flex-wrap justify-end gap-2">
                                    <Button variant="danger" disabled={locked} onClick={() => setAsking('delete')}>
                                        Delete
                                    </Button>
                                    {channel.type === 'webhook' && (
                                        <Button variant="default" disabled={locked} onClick={() => setAsking('rotate')}>
                                            New secret
                                        </Button>
                                    )}
                                    <Button variant="default" disabled={locked} onClick={() => setEditing(true)}>
                                        Edit
                                    </Button>
                                    <Button
                                        icon={Send}
                                        onClick={() => request('test')}
                                        loading={busy === 'test'}
                                        loadingText="Sending"
                                        disabled={locked && busy !== 'test'}
                                    >
                                        Send test
                                    </Button>
                                </div>
                            )}
                        </>
                    )}
                </Dialog>
                {question}
            </li>
        );
    }

    return (
        <li
            className="ui-lift relative flex flex-col gap-2.5 rounded-md px-2 py-3 hover:bg-hover [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line"
            aria-labelledby={`channel-${channel.id}`}
        >
            <div className="flex flex-wrap items-start gap-x-3 gap-y-3">
                <TypeMark type={channel.type} bad={last?.status === 'failed'} />
                <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-[3px]">
                    <div className="flex flex-wrap items-center gap-2">
                        <h3
                            id={`channel-${channel.id}`}
                            className="min-w-0 text-[12.5px] font-semibold [overflow-wrap:anywhere]"
                        >
                            {channel.name}
                        </h3>
                        <span className="inline-flex h-[17px] items-center rounded-[3px] border border-line-strong/70 px-[5px] font-mono text-[10px] text-fg-muted">
                            {typeLabel}
                        </span>
                        {unreached && <StatusPill tone="warn">Needs a mail server</StatusPill>}
                    </div>
                    <span className="font-mono text-[11px] text-fg-subtle [overflow-wrap:anywhere]">
                        {channel.target}
                    </span>
                </div>
                {canManage && (
                    <div className="ml-auto flex items-center justify-end gap-2">
                        <Menu label={`More actions for ${channel.name}`} items={menuItems} />
                        <Button
                            variant="default"
                            size="sm"
                            icon={Send}
                            onClick={() => request('test')}
                            loading={busy === 'test'}
                            loadingText="Sending"
                            disabled={busy !== null && busy !== 'test'}
                        >
                            Send test
                        </Button>
                    </div>
                )}
            </div>

            {hears}
            {outcome}
            {problem}
            {editor}
            {question}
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
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 font-mono text-[11px] text-fg-subtle">
                <span className="lbl">{prefix}</span>
                <StatusPill tone={look.tone}>{look.label}</StatusPill>
                <span className="font-sans text-[12px] text-fg">{label(delivery.event)}</span>
                <span aria-hidden="true">·</span>
                <Time at={delivery.created_at} />
                {delivery.response_code ? <span>HTTP {delivery.response_code}</span> : null}
                {delivery.attempts > 1 && <span>{plural(delivery.attempts, 'try', 'tries')}</span>}
            </p>
            {delivery.error && delivery.status !== 'sent' && (
                <p className="font-mono text-[11px] text-danger-fg [overflow-wrap:anywhere]">{delivery.error}</p>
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
    level: MinSeverity;
    onLevel: (level: MinSeverity) => void;
}

/** Checkbox cards for the events a channel hears about, each with what it means. */
function EventPicker({ eventTypes, value, onChange, error, legend, level, onLevel }: EventPickerProps) {
    const id = useId();
    const toggle = (event: string, on: boolean) =>
        onChange(
            on
                ? eventTypes.map((e) => e.value).filter((v) => v === event || value.includes(v))
                : value.filter((v) => v !== event),
        );
    const defaults = eventTypes.filter((event) => event.default).map((event) => event.value);
    const linkClass = 'min-h-7 rounded-md px-2 text-xs font-medium text-accent-fg hover:bg-hover';

    return (
        <fieldset className="flex flex-col gap-2" aria-describedby={error ? `${id}-error` : undefined}>
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                <legend className="text-[12.5px] font-semibold">{legend}</legend>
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
            <LevelField value={level} onChange={onLevel} />
            <LevelNote events={eventTypes.filter((event) => value.includes(event.value))} level={level} />
            <div className="-mx-2 grid grid-cols-1 gap-x-2 gap-y-1 sm:grid-cols-[repeat(auto-fill,minmax(230px,1fr))]">
                {eventTypes.map((event) => (
                    <label
                        key={event.value}
                        className="flex min-h-11 cursor-pointer items-start gap-2.5 rounded-md border border-transparent px-2 py-2 transition-colors motion-reduce:transition-none duration-[120ms] hover:bg-hover has-checked:border-line has-checked:bg-subtle has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)"
                    >
                        <Checkbox
                            checked={value.includes(event.value)}
                            onCheckedChange={(checked) => toggle(event.value, checked)}
                            aria-invalid={Boolean(error) || undefined}
                            className="mt-0.5"
                        />
                        <span className="flex min-w-0 flex-col gap-0.5">
                            <span className="text-[12.5px] font-medium">{event.label}</span>
                            <span className="text-[12px] leading-snug text-fg-muted">{event.description}</span>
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

interface ChannelFormData extends RulesForm {
    type: ChannelType;
    name: string;
    events: string[];
    url: string;
    bot_token: string;
    chat_id: string;
    email: string;
}

interface AddChannelProps {
    types: ChannelTypeOption[];
    eventTypes: EventTypeOption[];
    /** Changes on each "Add channel" click: scroll the form into view and focus its first field. */
    signal: number;
    mailReady: boolean;
    onClose: () => void;
}

function AddChannel({ types, eventTypes, signal, mailReady, onClose }: AddChannelProps) {
    const defaults = eventTypes.filter((event) => event.default).map((event) => event.value);
    const form = useForm<ChannelFormData>({
        type: types[0]?.value ?? 'webhook',
        name: '',
        events: defaults,
        url: '',
        bot_token: '',
        chat_id: '',
        email: '',
        ...rulesForm(),
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const fields = types.find((type) => type.value === form.data.type)?.fields ?? [];

    useEffect(() => {
        document.getElementById('add-channel-title')?.scrollIntoView({ block: 'start' });
        formRef.current?.querySelector<HTMLElement>('input[type="text"]')?.focus({ preventScroll: true });
    }, [signal]);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = rulesProblems(form.data);
        if (!form.data.name.trim()) {
            problems.name = 'Give the channel a name, like “#ops on Slack” or “On-call email”.';
        }
        if (form.data.events.length === 0 && !form.data.digest && !form.data.escalate) {
            problems.events = 'Pick at least one event, or turn on the summary or “Step in” below.';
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
            ...rulesPayload(data),
            ...Object.fromEntries(fields.map((field) => [field, data[field].trim()])),
        }));
        form.post(`${BASE}/channels`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onClose();
            },
            onError: focusError,
        });
    }

    return (
        <Card as="section" aria-labelledby="add-channel-title" className="ui-enter scroll-mt-20">
            <CardHeader
                id="add-channel-title"
                title="Add a channel"
                icon="bell"
                description="where alerts go, and which ones"
            />
            <form
                id="add-channel-form"
                ref={formRef}
                onSubmit={submit}
                noValidate
                className="flex max-w-3xl flex-col gap-5 px-4 pb-4"
            >
                <fieldset
                    role="radiogroup"
                    className="flex flex-col gap-1.5"
                    aria-invalid={errors.type ? true : undefined}
                    aria-describedby={errors.type ? 'channel-type-error' : undefined}
                >
                    <legend className="mb-1.5 text-[12.5px] font-medium">Where to</legend>
                    <div className="flex flex-wrap gap-1.5">
                        {types.map((type) => (
                            <label
                                key={type.value}
                                className="flex h-8 cursor-pointer items-center gap-2 rounded-md border border-line px-2.5 text-[12.5px] text-fg-muted transition-colors duration-[120ms] hover:border-line-strong hover:text-fg has-checked:border-accent-line has-checked:bg-accent-muted has-checked:font-medium has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring) pointer-coarse:h-10"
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
                                {type.value === 'email' && !mailReady && (
                                    <span className="text-[11px] font-normal text-fg-muted">needs a mail server</span>
                                )}
                            </label>
                        ))}
                    </div>
                    {errors.type && <ValidationMessage id="channel-type-error">{errors.type}</ValidationMessage>}
                </fieldset>
                {form.data.type === 'email' && !mailReady && (
                    <NoMailServer>You can add the inbox now. It gets nothing until the panel has one.</NoMailServer>
                )}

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
                    level={form.data.min_severity}
                    onLevel={(min_severity) => form.setData('min_severity', min_severity)}
                />

                <RulesFields
                    form={form.data}
                    errors={errors}
                    onChange={(changes) => form.setData((data) => ({ ...data, ...changes }))}
                />

                <ActionBar sticky cancel={onClose} busy={form.processing}>
                    <Button type="submit" loading={form.processing} loadingText="Adding">
                        Add channel
                    </Button>
                </ActionBar>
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
            {({ id, describedBy, invalid }) => {
                const all: ComponentPropsWithRef<typeof TextInput> = {
                    id,
                    mono: true,
                    'aria-describedby': describedBy,
                    'aria-invalid': invalid,
                    value,
                    onChange: (event) => onChange(event.target.value),
                    placeholder: meta.placeholder,
                    autoComplete: 'off',
                    autoCapitalize: 'none',
                    spellCheck: false,
                };
                return field === 'bot_token' ? (
                    <PasswordInput what="bot token" {...all} />
                ) : (
                    <TextInput
                        type={meta.type ?? 'text'}
                        inputMode={meta.type === 'url' ? 'url' : meta.type === 'email' ? 'email' : undefined}
                        {...all}
                    />
                );
            }}
        </Field>
    );
}

// -------------------------------------------------------------- edit channel

interface EditFormData extends RulesForm {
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
    unreached,
    onDone,
}: {
    channel: NotificationChannel;
    fields: ChannelField[];
    eventTypes: EventTypeOption[];
    unreached: boolean;
    onDone: () => void;
}) {
    const form = useForm<EditFormData>({
        name: channel.name,
        events: channel.events,
        url: '',
        bot_token: '',
        chat_id: '',
        email: '',
        ...rulesForm(channel),
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = rulesProblems(form.data);
        if (!form.data.name.trim()) {
            problems.name = 'Give the channel a name.';
        }
        if (form.data.events.length === 0 && !form.data.digest && !form.data.escalate) {
            problems.events =
                'Pick at least one event, or turn on the summary or “Step in” below. To silence the channel, delete it.';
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
            ...rulesPayload(data),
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
            className="flex flex-col gap-4 rounded-md border border-line bg-sunken p-4 max-sm:border-0 max-sm:bg-transparent max-sm:p-0 sm:ml-10"
        >
            {unreached && <NoMailServer>Nothing you choose here reaches {channel.target} yet.</NoMailServer>}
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
                level={form.data.min_severity}
                onLevel={(min_severity) => form.setData('min_severity', min_severity)}
            />
            <RulesFields
                form={form.data}
                errors={errors}
                onChange={(changes) => form.setData((data) => ({ ...data, ...changes }))}
            />
            <ActionBar sticky cancel={onDone} busy={form.processing}>
                <Button type="submit" loading={form.processing} loadingText="Saving" disabled={!form.isDirty}>
                    Save changes
                </Button>
            </ActionBar>
        </form>
    );
}

// ---------------------------------------------------------------- deliveries

/** Didn't arrive (yet): failed for good, or failed and waiting for another try. */
const isFailed = (delivery: NotificationDelivery) => delivery.status === 'failed' || delivery.status === 'retrying';

function Deliveries({ deliveries, label }: { deliveries: NotificationDelivery[]; label: (event: string) => string }) {
    const [failedOnly, setFailedOnly] = useState(false);
    const roomy = useRoomy();
    // One sheet for every row of a phone.
    const [picked, setPicked] = useState<NotificationDelivery | null>(null);
    const failedCount = deliveries.filter(isFailed).length;
    const shown = failedOnly ? deliveries.filter(isFailed) : deliveries;

    return (
        <Card as="section" aria-labelledby="deliveries-title">
            <CardHeader
                id="deliveries-title"
                title="Recent deliveries"
                icon="history"
                description={deliveries.length > 0 ? `The last ${plural(deliveries.length, 'message')}` : undefined}
                actions={
                    deliveries.length > 0 ? (
                        <button
                            type="button"
                            aria-pressed={failedOnly}
                            onClick={() => setFailedOnly((on) => !on)}
                            className={cn(
                                '-mr-2 inline-flex h-[26px] items-center gap-1.5 rounded-md px-2 text-[12px] font-medium transition-colors duration-[120ms] pointer-coarse:h-9',
                                failedOnly ? 'text-fg hover:bg-hover' : 'text-fg-muted hover:bg-hover hover:text-fg',
                            )}
                        >
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'grid size-3.5 place-items-center rounded-sm border',
                                    failedOnly ? 'border-accent bg-accent text-fg-on-accent' : 'border-line-strong',
                                )}
                            >
                                {failedOnly && <Check size={12} />}
                            </span>
                            <span className="trim-text">Failed only</span>
                            <span
                                className={cn('trim-text num', failedCount > 0 ? 'text-danger-fg' : 'text-fg-subtle')}
                            >
                                {failedCount}
                            </span>
                        </button>
                    ) : undefined
                }
            />
            {deliveries.length === 0 ? (
                <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-2.5 text-[12px] text-fg-subtle">
                    Nothing sent yet. Every alert and test shows here, newest first, with how the other end answered.
                </p>
            ) : shown.length === 0 ? (
                <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-2.5 text-[12px] text-fg-subtle">
                    None of the last {plural(deliveries.length, 'message')} failed.
                </p>
            ) : !roomy ? (
                <PhoneList rows={shown} noun="message">
                    {(delivery) => {
                        const look = deliveryLook[delivery.status] ?? deliveryLook.pending;
                        return (
                            <li key={delivery.id}>
                                <PhoneRow
                                    lead={<TypeMark type={delivery.channel_type} bad={delivery.status === 'failed'} />}
                                    title={delivery.title}
                                    end={<Time at={delivery.sent_at ?? delivery.created_at} mode="short" />}
                                    line={`${delivery.channel_name} · ${label(delivery.event)}`}
                                    lineEnd={<StatusPill tone={look.tone}>{look.label}</StatusPill>}
                                    onClick={() => setPicked(delivery)}
                                />
                            </li>
                        );
                    }}
                </PhoneList>
            ) : (
                <ul className="flex flex-col px-2 pb-2">
                    {shown.map((delivery) => {
                        const look = deliveryLook[delivery.status] ?? deliveryLook.pending;
                        const when = delivery.sent_at ?? delivery.created_at;
                        return (
                            <li
                                key={delivery.id}
                                className="ui-lift grid grid-cols-[28px_minmax(0,1fr)] items-start gap-x-[11px] gap-y-1.5 rounded-md px-2 py-[9px] hover:bg-hover sm:grid-cols-[28px_minmax(0,1fr)_auto]"
                            >
                                <TypeMark type={delivery.channel_type} bad={delivery.status === 'failed'} />
                                <span className="flex min-w-0 flex-col gap-[3px]">
                                    <span className="text-[12.5px] leading-[1.35] font-medium [overflow-wrap:anywhere]">
                                        {delivery.title}
                                    </span>
                                    <span className="flex flex-wrap items-center gap-x-1.5 font-mono text-[11px] text-fg-subtle">
                                        <span className="text-fg-2 [overflow-wrap:anywhere]">
                                            {delivery.channel_name}
                                        </span>
                                        <span aria-hidden="true">·</span>
                                        <span>{label(delivery.event)}</span>
                                        <span aria-hidden="true">·</span>
                                        <Time at={when} />
                                    </span>
                                    {delivery.error && delivery.status !== 'sent' && (
                                        <span className="font-mono text-[11px] text-danger-fg [overflow-wrap:anywhere]">
                                            {delivery.error}
                                        </span>
                                    )}
                                </span>
                                <span className="flex flex-wrap items-center gap-x-3 gap-y-1 max-sm:col-start-2 sm:flex-col sm:items-end sm:gap-1">
                                    <StatusPill tone={look.tone}>{look.label}</StatusPill>
                                    <span
                                        className={cn(
                                            'font-mono text-[11px] text-fg-subtle',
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
            <DeliverySheet delivery={picked} label={label} onClose={() => setPicked(null)} />
        </Card>
    );
}

function DeliverySheet({
    delivery,
    label,
    onClose,
}: {
    delivery: NotificationDelivery | null;
    label: (event: string) => string;
    onClose: () => void;
}) {
    const look = delivery && (deliveryLook[delivery.status] ?? deliveryLook.pending);
    return (
        <Dialog open={delivery !== null} onClose={onClose} title={delivery?.title} closeButton>
            {delivery && look && (
                <>
                    {delivery.error && delivery.status !== 'sent' && (
                        <p className="font-mono text-[12px] [overflow-wrap:anywhere] text-danger-fg">
                            {delivery.error}
                        </p>
                    )}
                    <Facts>
                        <Fact name="State">
                            <StatusPill tone={look.tone}>{look.label}</StatusPill>
                        </Fact>
                        <Fact name="Channel">{delivery.channel_name}</Fact>
                        <Fact name="Event">{label(delivery.event)}</Fact>
                        <Fact name="When">
                            <Time at={delivery.sent_at ?? delivery.created_at} mode="date" />
                        </Fact>
                        {delivery.response_code && <Fact name="Answer">HTTP {delivery.response_code}</Fact>}
                        <Fact name="Tries">{delivery.attempts}</Fact>
                    </Facts>
                </>
            )}
        </Dialog>
    );
}
