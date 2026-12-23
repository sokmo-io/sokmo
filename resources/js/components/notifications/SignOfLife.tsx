import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FoldedCard } from '@/components/Phone';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import type { Heartbeat } from '@/types/models';

const URL = '/notifications/sign-of-life';

/** The address the panel calls every minute, so somebody else notices when the panel itself is gone. */
export function SignOfLife({ heartbeat }: { heartbeat: Heartbeat }) {
    const [changing, setChanging] = useState(false);
    const [asking, setAsking] = useState(false);
    const [busy, setBusy] = useState(false);
    const roomy = useRoomy();
    const form = useForm({ url: '' });
    const open = !heartbeat.host || changing;

    function save(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!/^https?:\/\/\S+$/i.test(form.data.url.trim())) {
            form.setError('url', 'Enter the full URL, starting with https://.');
            return;
        }
        form.put(URL, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                setChanging(false);
            },
        });
    }

    function turnOff() {
        router.delete(URL, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onSuccess: () => setAsking(false),
            onFinish: () => setBusy(false),
        });
    }

    const chip = (
        <StatusChip tone={heartbeat.failing_since ? 'bad' : heartbeat.last_ok_at ? 'ok' : 'info'}>
            {heartbeat.failing_since ? 'failing' : heartbeat.last_ok_at ? 'works' : 'waiting'}
        </StatusChip>
    );
    const onlyYou = 'Only you, the panel’s owner, see this.';
    const body = (
        <>
            <p className="leading-normal text-fg-2">
                When the server of this panel is down, Sokmo cannot warn you. So Sokmo calls an address of your choice
                every minute. When the calls stop, the service behind that address warns you.
            </p>
            {heartbeat.host && !changing && (
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2.5">
                    <div className="flex min-w-0 flex-[1_1_220px] flex-col gap-1">
                        <span className="flex flex-wrap items-center gap-2">
                            <span className="font-mono text-[12px] [overflow-wrap:anywhere]">{heartbeat.host}</span>
                            {chip}
                        </span>
                        <span className="text-[12px] text-fg-muted">
                            {heartbeat.failing_since ? (
                                <>
                                    Failing since <Time at={heartbeat.failing_since} />. {heartbeat.error}
                                </>
                            ) : heartbeat.last_ok_at ? (
                                <>
                                    Last answer <Time at={heartbeat.last_ok_at} />.
                                </>
                            ) : (
                                'The first call goes out within a minute.'
                            )}
                        </span>
                    </div>
                    <div className="ml-auto flex gap-2">
                        <Button size="sm" variant="default" onClick={() => setAsking(true)}>
                            Turn off
                        </Button>
                        <Button size="sm" variant="default" onClick={() => setChanging(true)}>
                            Change
                        </Button>
                    </div>
                </div>
            )}
            {open && (
                <form onSubmit={save} noValidate className="flex flex-col gap-3">
                    <Field
                        label="Address to call"
                        hint="Get it from a service that expects regular calls and warns you when they stop. It must run somewhere else than this panel."
                        error={form.errors.url}
                    >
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
                                placeholder="https://example.com/ping/my-panel"
                                maxLength={500}
                                autoComplete="off"
                                autoCapitalize="none"
                                spellCheck={false}
                            />
                        )}
                    </Field>
                    <div className="flex justify-end gap-2">
                        {changing && (
                            <Button variant="default" onClick={() => setChanging(false)} disabled={form.processing}>
                                Cancel
                            </Button>
                        )}
                        <Button type="submit" loading={form.processing} loadingText="Calling it…">
                            Save and call it
                        </Button>
                    </div>
                </form>
            )}
        </>
    );
    const question = (
        <Dialog
            open={asking}
            onClose={() => setAsking(false)}
            locked={busy}
            title="Turn off the sign of life?"
            description={`Sokmo stops calling ${heartbeat.host ?? 'the address'}. Turn off the check at that service too, or it warns you.`}
        >
            <ActionBar cancel={() => setAsking(false)} busy={busy} focusCancel>
                <Button variant="destructive" loading={busy} loadingText="Turning off…" onClick={turnOff}>
                    Turn off
                </Button>
            </ActionBar>
        </Dialog>
    );
    if (!roomy) {
        return (
            <>
                <FoldedCard
                    icon="server"
                    title="Sign of life"
                    line={heartbeat.host ?? 'Not set up'}
                    end={heartbeat.host && chip}
                    about={onlyYou}
                >
                    <div className="flex flex-col gap-3 text-[13px]">{body}</div>
                </FoldedCard>
                {question}
            </>
        );
    }
    return (
        <Card as="section" aria-labelledby="sign-of-life-title">
            <CardHeader id="sign-of-life-title" title="Sign of life" icon="server" description={onlyYou} />
            <div className="flex max-w-3xl flex-col gap-3 px-4 pt-1 pb-4 text-[12.5px]">{body}</div>
            {question}
        </Card>
    );
}
