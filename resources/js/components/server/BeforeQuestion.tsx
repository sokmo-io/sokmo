import { useForm } from '@inertiajs/react';
import { useId, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { Alert } from '@/components/icons';
import { formatDate, plural } from '@/lib/format';
import type { IconName } from '@/lib/status';
import type { SokmoBefore } from '@/types/sokmoBefore';

import { AnotherServer } from './Found';

/** Whose key is on the server, as far as this Sokmo can prove it. */
function whoHasIt({ removed }: SokmoBefore) {
    return removed
        ? `Your team removed it from this Sokmo on ${formatDate(removed.at)}, when its name was ${removed.name}. The key on it is still the one from then.`
        : 'Sokmo cannot tell whether another Sokmo still manages it. If one does, it loses this server as soon as you connect it here. Look there first.';
}

function Row({ icon, title, children }: { icon: IconName; title: string; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[18px_minmax(0,1fr)] gap-x-2.5 px-3 py-2.5">
            <span aria-hidden="true" className="grid h-[18px] place-items-center text-fg-2">
                <Icon name={icon} size={16} />
            </span>
            <span className="text-[13px] leading-[18px] font-medium text-fg">{title}</span>
            <span className="col-start-2 text-[12.5px] leading-[18px] text-pretty text-fg-muted">{children}</span>
        </li>
    );
}

function WhatHappens({ sites }: { sites: number | null }) {
    return (
        <ul className="divide-y divide-line rounded-lg border border-line bg-subtle">
            {sites !== 0 && (
                <Row
                    icon="site"
                    title={
                        sites === null
                            ? 'Sites that are still on it'
                            : `${plural(sites, 'site')} ${sites === 1 ? 'is' : 'are'} still on it`
                    }
                >
                    Their files stay on the server. They do not come back to this panel, and a new site cannot use their
                    domains.
                </Row>
            )}
            <Row icon="database" title="Databases and files stay">
                Sokmo deletes nothing that is on this server.
            </Row>
            <Row icon="ssh-key" title="Sokmo puts its own key on it">
                The old key stops working at that moment. A Sokmo that still uses it can no longer manage this server.
            </Row>
        </ul>
    );
}

/**
 * The server was in Sokmo before. The key of that time is replaced only after this button, because another panel can
 * still use it.
 */
export function BeforeQuestion({ server, before }: { server: { id: string }; before: SokmoBefore }) {
    const form = useForm({ key: before.key });
    const errors = form.errors as Record<string, string | undefined>;
    const title = useId();

    function submit(event: FormEvent) {
        event.preventDefault();
        if (!form.processing) form.post(`/servers/${server.id}/reconnect`, { preserveScroll: true });
    }

    return (
        <form onSubmit={submit} aria-busy={form.processing} aria-labelledby={title} className="grid gap-3.5">
            <div className="grid grid-cols-[18px_minmax(0,1fr)] gap-x-2.5">
                <span aria-hidden="true" className="grid h-5 place-items-center text-attention-fg">
                    <Alert size={18} />
                </span>
                <h2 id={title} className="text-answer text-balance text-fg">
                    {before.refusal ? 'This server cannot be connected' : 'This server was in Sokmo before'}
                </h2>
                <p className="col-start-2 text-ui text-pretty text-fg-muted [overflow-wrap:anywhere]">
                    {before.refusal ?? whoHasIt(before)}
                </p>
            </div>
            {!before.refusal && <WhatHappens sites={before.sites} />}
            <FormAlert messages={[errors.server, errors.key]} />
            <ActionBar>
                <AnotherServer server={server} />
                {!before.refusal && (
                    <Button type="submit" variant="primary" loading={form.processing}>
                        Connect this server
                    </Button>
                )}
            </ActionBar>
        </form>
    );
}
