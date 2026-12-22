import { Link, useForm, usePage } from '@inertiajs/react';
import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { ConfirmIdentity } from '@/components/ConfirmIdentity';
import { FormAlert } from '@/components/FormAlert';
import { Select } from '@/components/Field';
import { SCOPES, ScopePicker } from '@/components/ScopePicker';
import type { TokenScope } from '@/types/models';

interface Props {
    nonce: string;
    client_name: string;
    redirect_host: string;
    loopback: boolean;
    verified: boolean;
    max_scope: TokenScope;
}

export default function Authorize({ nonce, client_name, redirect_host, loopback, verified, max_scope }: Props) {
    const { auth, team, teams = [] } = usePage().props;
    const form = useForm({ nonce, team_id: team?.id ?? '', scope: 'read' as TokenScope });
    const selected = teams.find((item) => item.id === form.data.team_id);
    const canGrant = selected?.role === 'owner' || selected?.role === 'admin';

    function decide(decision: 'deny' | 'allow') {
        form.transform((data) => ({ ...data, decision }));
        form.post('/oauth/authorize');
    }

    return (
        <AuthFrame features={false}>
            <div className="flex flex-col gap-5">
                <header className="flex flex-col gap-2">
                    <div
                        className={
                            verified ? 'text-xs font-medium text-success-fg' : 'text-xs font-medium text-fg-muted'
                        }
                    >
                        {verified ? 'Verified' : 'Unverified app'}
                    </div>
                    <h1 className="text-[22px] font-semibold leading-tight tracking-tight wrap-anywhere">
                        <bdi>{client_name}</bdi> wants to use Sokmo
                    </h1>
                    <p className="text-[13px] text-fg-muted">
                        Signed in as <strong className="font-medium text-fg">{auth.user?.name}</strong>{' '}
                        <Link
                            href="/logout"
                            as="button"
                            method="post"
                            className="ml-1 cursor-pointer text-accent-fg hover:underline"
                        >
                            Not you?
                        </Link>
                    </p>
                </header>
                <div className="rounded-md border border-line bg-sunken px-3 py-2.5 text-[13px] text-fg-2">
                    Sends you back to <bdi className="font-mono wrap-anywhere text-fg">{redirect_host}</bdi>
                    {loopback && (
                        <p className="mt-1 text-xs text-fg-muted">
                            Only allow this if you just started it from your own terminal.
                        </p>
                    )}
                </div>
                {teams.length > 1 ? (
                    <label className="flex flex-col gap-1.5 text-[12.5px] font-medium">
                        Workspace
                        <Select
                            name="team_id"
                            value={form.data.team_id}
                            onChange={(event) => form.setData('team_id', event.target.value)}
                        >
                            {teams.map((item) => (
                                <option key={item.id} value={item.id}>
                                    {item.name}
                                </option>
                            ))}
                        </Select>
                    </label>
                ) : (
                    <p className="text-[13px] text-fg-muted">
                        Workspace <strong className="ml-1 text-fg">{team?.name}</strong>
                    </p>
                )}
                {canGrant ? (
                    <div className="flex flex-col gap-2">
                        <ScopePicker
                            label="Access"
                            max={max_scope}
                            value={form.data.scope}
                            onChange={(scope) => form.setData('scope', scope)}
                        />
                        {max_scope !== 'admin' && (
                            <p className="text-[12px] leading-relaxed text-fg-muted wrap-anywhere">
                                <bdi>{client_name}</bdi> asked for{' '}
                                {SCOPES.find(({ value }) => value === max_scope)?.label}{' '}
                                {max_scope === 'read' ? 'only' : 'at most'}. To allow more, start again from the app.
                            </p>
                        )}
                    </div>
                ) : (
                    <p className="text-[13px] text-attention-fg">Only workspace owners and admins can connect apps.</p>
                )}
                <FormAlert messages={Object.values(form.errors)} />
                <ActionBar cancel={() => decide('deny')} busy={form.processing}>
                    <Button variant="primary" disabled={!canGrant || form.processing} onClick={() => decide('allow')}>
                        Allow
                    </Button>
                </ActionBar>
            </div>
            <ConfirmIdentity />
        </AuthFrame>
    );
}
