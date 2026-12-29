import type { ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { CommandText } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { onHold } from '@/components/ServerUpdates';
import { copyText } from '@/components/Ident';
import { formatNumber, plural } from '@/lib/format';
import type { ServerUpdates, SiteUnit } from '@/types/models';

export type FixKind = 'restart' | 'updates' | 'rename' | 'agent' | 'services' | 'disk';

const NAMED = 5;

/** "blog, shop, api, docs, wiki and 43 more". A server can have hundreds. */
export function siteNames(sites: SiteUnit[]): string {
    const names = sites.slice(0, NAMED).map((site) => site.name);
    const rest = sites.length - names.length;
    if (rest > 0) return `${names.join(', ')} and ${formatNumber(rest)} more`;
    return [names.slice(0, -1).join(', '), names.at(-1)].filter(Boolean).join(' and ');
}

const restarts =
    'Services that use an updated library may restart for a second, and a new kernel needs a restart of the server after.';
const keys = 'A newer sokmo-agent brings the current keys of the package sources that Sokmo set up.';

const fixes: Record<FixKind, { remote: string; title: (server: string) => string; effect: string }> = {
    restart: {
        remote: 'sudo reboot',
        title: (server) => `Restart ${server}`,
        effect: 'Nothing is hosted here yet, so nothing goes down.',
    },
    updates: {
        remote: 'sudo apt-get update && sudo apt-get upgrade -y',
        title: (server) => `Install the updates on ${server}`,
        effect: `It installs every waiting package, also those the server leaves to you. ${restarts}`,
    },
    rename: {
        remote: 'sudo apt-get update --allow-releaseinfo-change',
        title: (server) => `Accept the new name on ${server}`,
        effect: 'Run it only if the maker of the source announced the change. It accepts the new name of every source of the server, and reads them all again.',
    },
    agent: {
        remote: 'sudo apt-get update && sudo apt-get install --only-upgrade -y sokmo-agent',
        title: (server) => `Update sokmo-agent on ${server}`,
        effect: `${keys} The server also installs it by itself, within about a day.`,
    },
    services: {
        remote: 'sudo needrestart -r a',
        title: (server) => `Restart the services on ${server}`,
        effect: 'It restarts services that still run old copies of updated libraries. Requests they are handling can fail for a moment. Sites and PostgreSQL stay as they are: deploy a site to renew it.',
    },
    disk: {
        remote: 'sudo du -xh --max-depth=3 / /home 2>/dev/null | sort -rh | head -25',
        title: (server) => `See what fills the disk of ${server}`,
        effect: 'It lists the 25 largest folders, the largest first. It only reads, and can take a minute.',
    },
};

function instructions(kind: FixKind, updates?: ServerUpdates | null) {
    const waiting = updates?.waiting ?? [];
    const description = 'Sokmo can’t do this for you yet. Run this command in a terminal that has your SSH key:';
    if (kind === 'updates' && waiting.some(onHold)) {
        return {
            description,
            effect: `It leaves packages on hold alone. Updates that need them also wait. ${restarts}`,
        };
    }
    if (kind === 'agent') {
        const agent = waiting.find(({ held }) => held && /^sokmo-agent(?::[a-z0-9-]+)?$/.test(held));
        if (agent || updates?.agent_held) {
            return {
                description: (
                    <>
                        sokmo-agent is on hold. Check why first. To lift the hold, run{' '}
                        <code>sudo apt-mark unhold {agent?.held ?? 'sokmo-agent'}</code> on the server. Then run this
                        command in a terminal that has your SSH key.
                    </>
                ),
                effect: keys,
            };
        }
        // Whether a hold stops the agent too is unknown then.
        if (updates?.reason === 'plan') return { description, effect: keys };
    }
    return { description, effect: fixes[kind].effect };
}

/** Sokmo has no way to do these itself yet. It says so, and hands over the command and what the command does. */
export function FixDialog({
    kind,
    onClose,
    server,
    ssh,
    sites,
    updates,
}: {
    kind: FixKind | null;
    onClose: () => void;
    server: string;
    ssh: string;
    sites: SiteUnit[];
    updates?: ServerUpdates | null;
}) {
    const { remote, title } = fixes[kind ?? 'restart'];
    const { description, effect } = instructions(kind ?? 'restart', updates);
    const command = `${ssh} '${remote}'`;

    return (
        <Dialog open={kind !== null} onClose={onClose} title={title(server)} description={description}>
            <code className="rounded-md bg-code px-3 py-2 font-mono text-mono-sm [overflow-wrap:anywhere] text-code-fg select-all">
                <CommandText value={command} />
            </code>
            <p className="max-w-[68ch] text-[12.5px] leading-relaxed text-pretty text-fg-muted [overflow-wrap:anywhere]">
                {kind === 'restart' && sites.length > 0 ? (
                    <>
                        {sites.length === 1 ? 'The site on it stops' : `All ${plural(sites.length, 'site')} on it stop`}{' '}
                        answering for about 40 seconds: <span className="text-fg">{siteNames(sites)}</span>.
                    </>
                ) : (
                    effect
                )}
            </p>
            <ActionBar cancel={onClose} focusCancel>
                <Button
                    variant="primary"
                    onClick={() => {
                        copyText(command, 'the command');
                        onClose();
                    }}
                >
                    Copy the command
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** The quiet button at the end of a row. It opens a command, and says so. */
export function FixButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
    return (
        <Button variant="default" size="sm" onClick={onClick} aria-haspopup="dialog">
            {children}
        </Button>
    );
}
