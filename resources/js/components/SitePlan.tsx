import type { ReactNode } from 'react';

import { Database, GitBranch, GitHub, Globe, Rocket, Scheduler, Server, Worker } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { Context } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';

interface Step {
    icon: ReactNode;
    /** What stands here, for a reader and while it is empty. */
    label: string;
    value?: string;
    below?: ReactNode;
}

function Chip({ icon, on, children }: { icon: ReactNode; on: boolean; children: ReactNode }) {
    return (
        <li
            className={cn(
                'inline-flex min-h-6 min-w-0 items-center gap-1.5 rounded-md border px-1.5 text-[11.5px] leading-4 transition-colors duration-200',
                on ? 'border-line-strong text-fg' : 'border-line text-fg-muted',
            )}
        >
            {icon}
            <span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
        </li>
    );
}

/** What Sokmo will make, from the repository to the address. It fills in while a person chooses. */
export function SitePlan({
    repository,
    branch,
    known,
    build,
    server,
    domain,
    php,
    database,
    workers,
}: {
    repository: string;
    branch: string;
    /** False until it is clear what the app is. Then it promises no build and no programs. */
    known: boolean;
    /** Whether the branch has a build workflow. Null: not known yet. */
    build: boolean | null;
    server?: string;
    domain: string;
    /** The version of a Laravel PHP site. */
    php?: string | null;
    /** Null: the site gets no database. `on` names another server. */
    database: { on?: string } | null;
    workers: number;
}) {
    const steps: Step[] = [
        {
            icon: <GitHub size={16} />,
            label: 'Repository',
            value: repository.split('/').at(-1),
            below: branch && (
                <span className="flex min-w-0 items-start gap-1 text-xs leading-4 text-fg-muted">
                    <GitBranch size={12} aria-hidden="true" className="mt-0.5" />
                    <span className="min-w-0 [overflow-wrap:anywhere]">{branch}</span>
                </span>
            ),
        },
        {
            icon: <Rocket size={16} />,
            label: known && build === false ? 'Build, waits for a workflow' : 'Build',
            value: known && build ? 'GitHub Actions' : undefined,
        },
        {
            icon: <Server size={16} />,
            label: 'Server',
            value: server,
            below: known && (
                <ul className="flex flex-wrap gap-1.5 pt-0.5">
                    {php && (
                        <Chip on={!!server} icon={<PartMark part="php" size={14} />}>
                            PHP {php}
                        </Chip>
                    )}
                    {database && (
                        <Chip
                            on={!!server}
                            icon={
                                server && !database.on ? (
                                    <PartMark part="postgresql" size={14} />
                                ) : (
                                    <Database size={14} />
                                )
                            }
                        >
                            {database.on ? `Database on ${database.on}` : 'Database'}
                        </Chip>
                    )}
                    <Chip on={!!server} icon={<Worker size={14} />}>
                        {plural(workers, 'worker')}
                    </Chip>
                    <Chip on={!!server} icon={<Scheduler size={14} />}>
                        Schedule
                    </Chip>
                </ul>
            ),
        },
        { icon: <Globe size={16} />, label: 'Web address', value: domain || undefined },
    ];
    return (
        <Context icon="site" title="What Sokmo will make">
            <ol>
                {steps.map(({ icon, label, value, below }, index) => (
                    <li key={index} className="relative grid grid-cols-[2rem_minmax(0,1fr)] gap-3 pb-3.5 last:pb-0">
                        {index < steps.length - 1 && (
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'absolute top-8 bottom-0 left-4 w-px transition-colors duration-200',
                                    steps[index + 1].value ? 'bg-line-strong' : 'bg-line',
                                )}
                            />
                        )}
                        <span
                            aria-hidden="true"
                            className={cn(
                                'grid size-8 place-items-center rounded-md border transition-colors duration-200',
                                value ? 'border-line-strong bg-subtle text-fg' : 'border-line text-fg-muted',
                            )}
                        >
                            {icon}
                        </span>
                        <div className="grid min-w-0 content-start gap-1 pt-1.5">
                            <p
                                className={cn(
                                    'leading-5 [overflow-wrap:anywhere]',
                                    value ? 'font-medium text-fg' : 'text-fg-muted',
                                )}
                            >
                                {value && <span className="sr-only">{label}: </span>}
                                {value ?? label}
                            </p>
                            {below}
                        </div>
                    </li>
                ))}
            </ol>
        </Context>
    );
}
