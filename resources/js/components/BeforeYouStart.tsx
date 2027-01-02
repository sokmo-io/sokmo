import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { BrandMark, partName } from '@/components/icons/Chips';
import { Logo } from '@/components/Logo';
import { tile } from '@/components/Tile';
import { Context } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import type { ServerRole, WebServer } from '@/types/models';

/** What a server needs before it is added, and what Sokmo puts on it. */
export function BeforeYouStart({
    role,
    webServer,
    postgresVersion,
}: {
    role: ServerRole;
    webServer: WebServer;
    postgresVersion: number;
}) {
    return (
        <Context icon="terminal" title="Before you start" fold="What the server needs, and what Sokmo sets up">
            <SpecList
                label="The server"
                rows={[
                    { mark: <BrandMark name="ubuntu" />, text: 'Ubuntu 24.04 or 26.04 LTS, x86-64' },
                    { mark: <Icon name="memory" size={16} />, text: '1 GB RAM and 2 GB free disk or more' },
                    {
                        mark: <Icon name="firewall" size={16} />,
                        text: role === 'database' ? 'SSH port open (usually 22)' : 'Ports 22, 80 and 443 open',
                    },
                ]}
            />
            <SpecList
                className="mt-2"
                label="Sokmo sets up"
                rows={[
                    ...(role !== 'app'
                        ? [
                              {
                                  mark: <BrandMark name="postgresql" />,
                                  text: `PostgreSQL ${postgresVersion}`,
                              },
                          ]
                        : []),
                    ...(role !== 'database'
                        ? [
                              {
                                  mark: <BrandMark name={webServer} />,
                                  text: `${partName(webServer)} with automatic HTTPS`,
                              },
                          ]
                        : []),
                    { mark: <Logo wordmark={false} size={15} />, text: 'The Sokmo agent' },
                ]}
            />
            <p className="border-t border-line pt-3">
                You paste one command on the server. Nothing changes until its checks pass.
            </p>
        </Context>
    );
}

function SpecList({
    label,
    rows,
    className,
}: {
    label: string;
    rows: { mark: ReactNode; text: string }[];
    className?: string;
}) {
    return (
        <section className={className}>
            <h3 className="lbl mb-2">{label}</h3>
            <ul className="grid gap-2">
                {rows.map((row) => (
                    <li key={row.text} className="flex items-center gap-2.5 text-ui text-fg-2">
                        <span className={cn(tile.sm, 'border border-line bg-raised text-fg-muted')}>{row.mark}</span>
                        {row.text}
                    </li>
                ))}
            </ul>
        </section>
    );
}
