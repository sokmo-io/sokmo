import type { ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { copyText } from '@/components/Ident';
import { plural } from '@/lib/format';
import type { SiteUnit } from '@/types/models';

export type FixKind = 'reboot' | 'updates' | 'services' | 'disk';

function fixes(sites: number): Record<FixKind, { remote: string; title: string; consequence: string }> {
    return {
        reboot: {
            remote: 'sudo reboot',
            title: 'Reboot this server?',
            consequence:
                sites === 0
                    ? 'Nothing is hosted here yet, so nothing goes down.'
                    : sites === 1
                      ? 'The site on it stops answering for about 40 seconds while the server restarts.'
                      : `All ${plural(sites, 'site')} on it stop answering for about 40 seconds while the server restarts.`,
        },
        updates: {
            remote: 'sudo apt-get update && sudo apt-get upgrade -y',
            title: 'Install updates now?',
            consequence:
                'Installs every waiting package, also those the server leaves to you. Services that use an updated library may restart for a second, and a new kernel needs a reboot after.',
        },
        services: {
            remote: 'sudo needrestart -r a',
            title: 'Restart services on old files?',
            consequence:
                'Restarts services that still run old copies of updated libraries. Requests they are handling can fail for a moment. Sites and PostgreSQL stay as they are: deploy a site to renew it.',
        },
        disk: {
            remote: 'sudo du -xh --max-depth=3 / /home 2>/dev/null | sort -rh | head -25',
            title: 'What fills the disk?',
            consequence: 'Lists the 25 largest folders, the largest first. It only reads, and can take a minute.',
        },
    };
}

/**
 * What a fix does to the sites, and the command that does it. Sokmo has no
 * route for these yet, so the dialog hands over the command instead of
 * pretending to run it.
 */
export function FixDialog({
    kind,
    onClose,
    ssh,
    sites,
}: {
    kind: FixKind | null;
    onClose: () => void;
    ssh: string;
    sites: SiteUnit[];
}) {
    const { remote, title, consequence } = fixes(sites.length)[kind ?? 'reboot'];
    const command = `${ssh} '${remote}'`;

    return (
        <Dialog open={kind !== null} onClose={onClose} title={title} description={consequence}>
            {kind === 'reboot' && sites.length > 0 && (
                <ul aria-label="Sites that go down" className="flex flex-col gap-1 border-y border-line-muted py-2">
                    {sites.map((site) => (
                        <li key={site.id} className="min-w-0 text-ui text-fg">
                            <span className="block truncate" title={site.name}>
                                {site.name}
                            </span>
                            <span className="block truncate text-xs text-fg-muted" title={site.domain}>
                                {site.domain}
                            </span>
                        </li>
                    ))}
                </ul>
            )}
            <div className="flex flex-col gap-1.5">
                <p className="text-ui text-fg-muted">
                    Sokmo can’t run this from the panel yet. Run it from a terminal that has your SSH key:
                </p>
                <code className="rounded-md bg-code px-3 py-2 font-mono text-mono-sm break-all text-code-fg">
                    {command}
                </code>
            </div>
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

/** The quiet button at the end of a problem row. */
export function FixButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
    return (
        <Button variant="default" size="sm" onClick={onClick} aria-haspopup="dialog">
            {children}
        </Button>
    );
}
