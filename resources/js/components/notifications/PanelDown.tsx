import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { ArrowRight, Bell, ExternalLink, Pulse, Server, X } from '@/components/icons';
import { IconTile } from '@/components/Tile';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import type { Heartbeat } from '@/types/models';

const URL = '/notifications/sign-of-life';
const TITLE = 'Get told when Sokmo is down';

/** The way between two tiles, with what goes over it. */
function Way({ says, tone }: { says: string; tone: 'call' | 'none' | 'alert' }) {
    const ink = { call: 'text-success-fg', none: 'text-fg-muted', alert: 'text-danger-fg' }[tone];
    return (
        <span className={cn('flex min-w-0 flex-1 flex-col items-center gap-0.5 text-[12px] leading-4', ink)}>
            {says}
            <span aria-hidden="true" className="flex w-full items-center">
                <i className={cn('h-0 flex-1 border-t border-current', tone === 'none' && 'border-dashed')} />
                {tone === 'none' ? <X size={12} /> : <ArrowRight size={12} className="-ml-2" />}
                {tone === 'none' && <i className="h-0 flex-1 border-t border-dashed border-current" />}
            </span>
            {/* The line stands at the middle of the tiles. */}
            <span aria-hidden="true" className="h-3" />
        </span>
    );
}

function Case({ when, up }: { when: string; up: boolean }) {
    return (
        <li className="flex flex-col gap-2">
            <span className="text-[12.5px] leading-[18px] font-medium">{when}</span>
            <span className="flex items-center gap-2">
                <IconTile icon={Server} tone={up ? 'ok' : 'bad'} />
                <Way says={up ? 'ping' : 'no ping'} tone={up ? 'call' : 'none'} />
                <IconTile icon={Pulse} />
                <Way says={up ? 'quiet' : 'warns you'} tone={up ? 'none' : 'alert'} />
                <IconTile icon={Bell} tone={up ? 'plain' : 'bad'} />
            </span>
        </li>
    );
}

/** What the other service does while the panel runs, and when it does not. */
const Picture = () => (
    <div className="flex flex-col gap-3 rounded-lg border border-line bg-raised/40 px-3 py-3.5 sm:px-4">
        <ol className="flex flex-col gap-3.5">
            <Case when="Every minute" up />
            <Case when="The panel or a worker is down" up={false} />
        </ol>
        <p aria-hidden="true" className="flex justify-between text-[12px] leading-4 text-fg-muted">
            <span>Sokmo</span>
            <span>The other service</span>
            <span>You</span>
        </p>
    </div>
);

/** The address the panel calls every minute, so somebody else notices when the panel itself is gone. */
export function PanelDown({ heartbeat }: { heartbeat: Heartbeat }) {
    const [editing, setEditing] = useState(false);
    const [asking, setAsking] = useState(false);
    const [busy, setBusy] = useState(false);
    const form = useForm({ url: '' });

    function close() {
        setEditing(false);
        form.reset();
        form.clearErrors();
    }

    function save(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!/^https?:\/\/\S+$/i.test(form.data.url.trim())) {
            form.setError('url', 'Paste the full address, starting with https://.');
            return;
        }
        form.put(URL, { preserveScroll: true, onSuccess: close });
    }

    function turnOff() {
        router.delete(URL, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onSuccess: () => setAsking(false),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <>
            <Card as="section" aria-labelledby="panel-down-title">
                <CardHeader
                    id="panel-down-title"
                    title={TITLE}
                    icon={Pulse}
                    under={
                        !heartbeat.host ? (
                            'Optional. Sokmo pings another service, and it warns you when the pings stop.'
                        ) : (
                            <>
                                <span className="font-mono text-[12px] text-fg-2">{heartbeat.host}</span>{' '}
                                {heartbeat.failing_since ? (
                                    <>
                                        has had no successful ping since <Time at={heartbeat.failing_since} />.{' '}
                                        {heartbeat.error}
                                    </>
                                ) : heartbeat.last_ok_at ? (
                                    <>
                                        answered the last ping <Time at={heartbeat.last_ok_at} />.
                                    </>
                                ) : (
                                    'gets its first ping within a minute.'
                                )}
                            </>
                        )
                    }
                    actions={
                        <>
                            {heartbeat.host && (
                                <Button size="sm" variant="default" onClick={() => setAsking(true)}>
                                    Turn off
                                </Button>
                            )}
                            <Button size="sm" variant="default" onClick={() => setEditing(true)}>
                                {heartbeat.host ? 'Change' : 'Set up'}
                            </Button>
                        </>
                    }
                >
                    {heartbeat.host && (
                        <StatusPill tone={heartbeat.failing_since ? 'bad' : heartbeat.last_ok_at ? 'ok' : 'info'}>
                            {heartbeat.failing_since ? 'Failing' : heartbeat.last_ok_at ? 'Works' : 'Waiting'}
                        </StatusPill>
                    )}
                </CardHeader>
            </Card>
            <Dialog
                open={editing}
                onClose={close}
                locked={form.processing}
                closeButton
                guide="sokmo-down"
                size="lg"
                title={TITLE}
                description={
                    heartbeat.host
                        ? `The new address replaces ${heartbeat.host}. Pause the old check there, or it warns you.`
                        : 'Sokmo pings another service every minute. When the pings stop, that service warns you.'
                }
            >
                <Picture />
                <form onSubmit={save} noValidate className="flex flex-col gap-4">
                    <ol className="flex list-decimal flex-col gap-1.5 pl-5 text-[12.5px] leading-[18px] text-fg-2 marker:text-fg-subtle">
                        <li>
                            Create a free account and a check at{' '}
                            <a
                                href="https://healthchecks.io"
                                target="_blank"
                                rel="noopener noreferrer"
                                className="tap-compact inline-flex items-center gap-1 text-fg underline decoration-line-strong underline-offset-3 hover:decoration-current"
                            >
                                Healthchecks.io
                                <ExternalLink size={12} aria-hidden="true" />
                                <span className="sr-only">(opens in a new tab)</span>
                            </a>
                            , or at a service like it.
                        </li>
                        <li>
                            Set the check’s <strong className="font-medium text-fg">Period</strong> and{' '}
                            <strong className="font-medium text-fg">Grace Time</strong> to 5 minutes.
                        </li>
                        <li>Copy its ping URL and paste it here, so Sokmo knows where to ping.</li>
                    </ol>
                    <Field label="Ping URL" error={form.errors.url}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                mono
                                type="url"
                                inputMode="url"
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.url}
                                onChange={(event) => {
                                    form.setData('url', event.target.value);
                                    if (form.errors.url) form.clearErrors('url');
                                }}
                                placeholder="https://hc-ping.com/your-check"
                                maxLength={500}
                                autoComplete="off"
                                autoCapitalize="none"
                                spellCheck={false}
                            />
                        )}
                    </Field>
                    <ActionBar>
                        <Button type="submit" loading={form.processing} loadingText="Sending a ping">
                            {heartbeat.host ? 'Save' : 'Turn on'}
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
            <Dialog
                open={asking}
                onClose={() => setAsking(false)}
                locked={busy}
                title="Turn this off?"
                description={`Sokmo stops pinging ${heartbeat.host ?? 'the address'}. Pause the check there too, or it warns you.`}
            >
                <ActionBar cancel={() => setAsking(false)} busy={busy} focusCancel>
                    <Button variant="destructive" loading={busy} loadingText="Turning off" onClick={turnOff}>
                        Turn off
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}
