import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Fact, Facts, SheetRow } from '@/components/Phone';
import { StatusPill } from '@/components/Badge';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { useRoomy } from '@/hooks/useWide';
import type { RememberedDevice } from '@/types/pages';

const EVERYWHERE = 'everywhere';

export function RememberedDevices({ devices }: { devices: RememberedDevice[] }) {
    const [busy, setBusy] = useState<string>();
    const roomy = useRoomy();

    function signOut(what: string, url: string) {
        router.delete(url, {
            preserveScroll: true,
            onStart: () => setBusy(what),
            onError: () => notify('error', 'Couldn’t sign out. Please try again.'),
            onFinish: () => setBusy(undefined),
        });
    }

    const signOutButton = (device: RememberedDevice) => (
        <Button
            variant="default"
            className="shrink-0"
            aria-label={`Sign out ${device.name}${device.is_current ? ' (this device)' : ''}`}
            loading={busy === device.id}
            disabled={busy !== undefined && busy !== device.id}
            onClick={() => signOut(device.id, `/settings/security/devices/${device.id}`)}
        >
            Sign out
        </Button>
    );

    return (
        <Card as="section" aria-labelledby="devices-title">
            <CardHeader id="devices-title" title="Remembered devices" icon="https" />
            <CardBody className="flex flex-col gap-3 text-[12.5px]">
                <p className="leading-relaxed text-fg-muted">
                    {devices.length > 0
                        ? 'These browsers stay signed in for 30 days from the day you signed in. Sign out any you don’t recognise, then change your password.'
                        : 'No browser is remembered. To skip signing in for 30 days, choose “Stay signed in” when you sign in.'}
                </p>
                {devices.length > 0 && (
                    <ul className="divide-y divide-line border-y border-line max-sm:-mx-4">
                        {devices.map((device) =>
                            !roomy ? (
                                <li key={device.id}>
                                    <SheetRow
                                        title={device.name}
                                        line={<Time prefix="Last used " at={device.last_used_at} />}
                                        lineEnd={device.is_current && <StatusPill tone="ok">This device</StatusPill>}
                                    >
                                        <Facts>
                                            <Fact name="Last used">
                                                <Time at={device.last_used_at} />
                                            </Fact>
                                            {device.ip_address && <Fact name="From">{device.ip_address}</Fact>}
                                            <Fact name="Until">
                                                <Time at={device.expires_at} mode="date" />
                                            </Fact>
                                        </Facts>
                                        <div className="flex justify-end">{signOutButton(device)}</div>
                                    </SheetRow>
                                </li>
                            ) : (
                                <li key={device.id} className="flex items-center justify-between gap-3 py-3">
                                    <div className="min-w-0">
                                        <p className="flex flex-wrap items-center gap-x-2 gap-y-1 font-medium">
                                            <span className="[overflow-wrap:anywhere]">{device.name}</span>
                                            {device.is_current && <StatusPill tone="ok">This device</StatusPill>}
                                        </p>
                                        <p className="mt-0.5 text-xs text-fg-muted [overflow-wrap:anywhere]">
                                            <Time prefix="Last used " at={device.last_used_at} />
                                            {device.ip_address && ` from ${device.ip_address}`} ·{' '}
                                            <Time prefix="Until " at={device.expires_at} mode="date" />
                                        </p>
                                    </div>
                                    {signOutButton(device)}
                                </li>
                            ),
                        )}
                    </ul>
                )}
                <ActionBar>
                    <ConfirmButton
                        variant="danger"
                        question="Sign out everywhere?"
                        description="Every browser is signed out, this one too, and no device is remembered any more. Access tokens and connected apps keep working."
                        confirmLabel="Sign out everywhere"
                        busyLabel="Signing out"
                        busy={busy === EVERYWHERE}
                        disabled={busy !== undefined && busy !== EVERYWHERE}
                        onConfirm={() => signOut(EVERYWHERE, '/settings/security/sessions')}
                    >
                        Sign out everywhere
                    </ConfirmButton>
                </ActionBar>
            </CardBody>
        </Card>
    );
}
