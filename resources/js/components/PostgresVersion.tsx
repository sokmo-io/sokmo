import { useState } from 'react';

import { ChoiceBadge } from '@/components/ChoiceBadge';
import { ChevronDown } from '@/components/icons';
import { PostgresqlLogo } from '@/components/icons/Logos';
import { VersionList } from '@/components/VersionList';
import { formatMonth } from '@/lib/format';

export interface PostgresChoice {
    version: number;
    /** The day of its last fixes, such as "2030-11-14". */
    until: string;
}

/** Which PostgreSQL a new server gets: the suggested one in one line, and the others when someone asks. */
export function PostgresVersion({
    versions,
    suggested,
    value,
    onChange,
    error,
}: {
    versions: PostgresChoice[];
    suggested: number;
    value: number;
    onChange: (version: number) => void;
    error?: string;
}) {
    const [open, setOpen] = useState(false);
    const mark = (version: number) => (version === suggested ? 'suggested' : version > suggested ? 'new' : undefined);
    const badge = mark(value);
    const until = versions.find((one) => one.version === value)?.until;
    return (
        <div className="flex flex-col gap-1.5">
            <p className="text-[12.5px] font-medium text-fg">Database</p>
            <details
                open={open || Boolean(error)}
                onToggle={(event) => setOpen(event.currentTarget.open)}
                className="group rounded-md border border-line"
            >
                <summary className="flex min-h-13 cursor-pointer list-none items-center gap-3 rounded-md px-3 py-2 transition-colors duration-[120ms] hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring) [&::-webkit-details-marker]:hidden">
                    <PostgresqlLogo size={24} aria-hidden="true" className="shrink-0" />
                    <span className="grid min-w-0 flex-1">
                        <span className="text-ui font-medium text-fg">PostgreSQL {value}</span>
                        {until && <span className="text-xs text-fg-muted">Gets fixes until {formatMonth(until)}</span>}
                    </span>
                    {badge && <ChoiceBadge mark={badge} />}
                    <ChevronDown
                        size={16}
                        aria-hidden="true"
                        className="shrink-0 text-fg-muted transition-transform duration-[160ms] group-open:rotate-180"
                    />
                </summary>
                <div className="grid gap-2 border-t border-line-muted p-1 pt-2">
                    <VersionList
                        plain
                        legend="PostgreSQL version"
                        name="postgres_version"
                        value={String(value)}
                        onChange={(version) => onChange(Number(version))}
                        error={error}
                        options={versions.map(({ version, until }) => ({
                            value: String(version),
                            label: String(version),
                            until,
                            badge: mark(version),
                        }))}
                    />
                    <p className="prose-width px-2 pb-2 text-xs leading-relaxed text-fg-muted">
                        {suggested} is the newest that has had a year of fixes. Choose an older one only for an app that
                        needs it. A server keeps its version.
                    </p>
                </div>
            </details>
            <p className="text-xs leading-relaxed text-fg-muted">
                You can add MySQL or MariaDB later, on the server’s Databases tab or with a new site.
            </p>
        </div>
    );
}
