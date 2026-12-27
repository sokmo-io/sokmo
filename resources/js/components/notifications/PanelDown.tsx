import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import type { IconSource } from '@/components/Icon';
import { ArrowRight, Bell, ExternalLink, Pulse, Server } from '@/components/icons';
import { IconTile } from '@/components/Tile';
import { Time } from '@/components/Time';
import type { Heartbeat } from '@/types/models';

const URL = '/notifications/sign-of-life';
const TITLE = 'Who warns you when Sokmo is down?';

function Place({ icon, name, children }: { icon: IconSource; name: string; children: ReactNode }) {
    return (
        <li className="flex min-w-0 flex-1 flex-col items-center gap-2 text-center">
            <IconTile icon={icon} size="lg" />
            <span className="flex min-w-0 flex-col">
                <span className="text-[12.5px] leading-[18px] font-medium">{name}</span>
                <span className="text-[12px] leading-4 text-fg-muted">{children}</span>
            </span>
        </li>
    );
}

const Arrow = () => (
    <li aria-hidden="true" className="mt-3.5 shrink-0 text-fg-subtle">
        <ArrowRight size={16} />
    </li>
);

/** Who warns whom: the panel cannot say that its own server is gone. */
const Picture = () => (
    <ol className="flex gap-1 rounded-lg border border-line bg-raised/40 px-2 py-3.5 sm:gap-2 sm:px-4">
        <Place icon={Server} name="Sokmo">
            says “I’m up” every minute
        </Place>
        <Arrow />
        <Place icon={Pulse} name="Another service">
            notices when Sokmo goes quiet
        </Place>
        <Arrow />
        <Place icon={Bell} name="You">
            get its message
        </Place>
    </ol>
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
        <Card
            as="section"
            aria-labelledby="panel-down-title"
            className="flex flex-wrap items-center gap-x-3 gap-y-3 px-4 py-3.5"
        >
            <IconTile icon={Pulse} />
            <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-0.5">
                <h2 id="panel-down-title" className="flex flex-wrap items-center gap-2 text-title">
                    {TITLE}
                    {heartbeat.host && (
                        <StatusPill tone={heartbeat.failing_since ? 'bad' : heartbeat.last_ok_at ? 'ok' : 'info'}>
                            {heartbeat.failing_since ? 'Failing' : heartbeat.last_ok_at ? 'Works' : 'Waiting'}
                        </StatusPill>
                    )}
                </h2>
                <p className="text-[12.5px] leading-[18px] text-fg-muted">
                    {!heartbeat.host ? (
                        'Optional. Sokmo watches your sites, and another service can watch Sokmo.'
                    ) : (
                        <>
                            <span className="font-mono text-[12px] [overflow-wrap:anywhere] text-fg-2">
                                {heartbeat.host}
                            </span>{' '}
                            {heartbeat.failing_since ? (
                                <>
                                    has not answered since <Time at={heartbeat.failing_since} />. {heartbeat.error}
                                </>
                            ) : heartbeat.last_ok_at ? (
                                <>
                                    warns you. Last call <Time at={heartbeat.last_ok_at} />.
                                </>
                            ) : (
                                'gets its first call within a minute.'
                            )}
                        </>
                    )}
                </p>
            </div>
            <div className="ml-auto flex gap-2">
                {heartbeat.host && (
                    <Button size="sm" variant="default" onClick={() => setAsking(true)}>
                        Turn off
                    </Button>
                )}
                <Button size="sm" variant="default" onClick={() => setEditing(true)}>
                    {heartbeat.host ? 'Change' : 'Set up'}
                </Button>
            </div>

            <Dialog
                open={editing}
                onClose={close}
                locked={form.processing}
                closeButton
                size="lg"
                title={TITLE}
                description="Sokmo watches your sites, but nobody watches Sokmo. Another service can."
            >
                <Picture />
                <form onSubmit={save} noValidate className="flex flex-col gap-4">
                    <ol className="flex list-decimal flex-col gap-1.5 pl-5 text-[12.5px] leading-[18px] text-fg-2 marker:text-fg-subtle">
                        <li>
                            Create a check at a service like{' '}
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
                            . It has a free plan.
                        </li>
                        <li>
                            Set its <strong className="font-medium text-fg">Period</strong> and{' '}
                            <strong className="font-medium text-fg">Grace Time</strong> to 5 minutes.
                        </li>
                        <li>Copy the address it gives you, and paste it here.</li>
                    </ol>
                    <Field label="Address from the service" error={form.errors.url}>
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
                        <Button type="submit" loading={form.processing} loadingText="Calling it">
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
                description={`Sokmo stops calling ${heartbeat.host ?? 'the address'}. Pause the check there too, or it warns you.`}
            >
                <ActionBar cancel={() => setAsking(false)} busy={busy} focusCancel>
                    <Button variant="destructive" loading={busy} loadingText="Turning off" onClick={turnOff}>
                        Turn off
                    </Button>
                </ActionBar>
            </Dialog>
        </Card>
    );
}
