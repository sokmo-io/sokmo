import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

import { Icon } from './Icon';
import { StepIcon, type StepState } from './Steps';

/** How an app server and its database server hold together. Only `connected` is a line without gaps. */
export type WireState = 'connected' | 'waiting' | 'broken' | 'untested';

const wires: Record<WireState, { line: string; ring: string }> = {
    connected: { line: 'text-accent-fg', ring: 'border-accent-fg text-accent-fg' },
    waiting: { line: 'text-info-fg', ring: 'border-info-fg text-info-fg' },
    broken: { line: 'text-danger-fg', ring: 'border-danger-fg text-danger-fg' },
    untested: { line: 'text-line-strong', ring: 'border-line-strong text-fg-muted' },
};

/** The app server, the line, and the database server. On a phone they stand below each other. */
export function PairMap({
    app,
    database,
    wire,
    label,
    mark,
}: {
    app: ReactNode;
    database: ReactNode;
    wire: WireState;
    label: ReactNode;
    /** In the ring on the line. */
    mark: ReactNode;
}) {
    const { line, ring } = wires[wire];
    const whole = wire === 'connected';
    return (
        <div className="grid grid-cols-1 md:grid-cols-[minmax(0,1fr)_126px_minmax(0,1fr)]">
            {app}
            {/* Its middle is the middle of the 36 px box in the head of both cards. */}
            <div className={cn('relative h-14 md:h-auto', line)}>
                <span
                    aria-hidden="true"
                    className={cn(
                        'absolute inset-y-0 left-[34px] w-0.5 bg-[repeating-linear-gradient(180deg,currentColor_0_5px,transparent_5px_10px)] transition-opacity duration-200 md:inset-x-0 md:top-8 md:bottom-auto md:h-0.5 md:w-auto md:bg-[repeating-linear-gradient(90deg,currentColor_0_5px,transparent_5px_10px)]',
                        whole && 'opacity-0',
                    )}
                />
                {/* Grows from the app server to the database server when the test has passed. */}
                <span
                    aria-hidden="true"
                    className={cn(
                        'absolute inset-y-0 left-[34px] w-0.5 origin-top bg-current transition-[scale] duration-[280ms] ease-out motion-reduce:transition-none md:inset-x-0 md:top-8 md:bottom-auto md:h-0.5 md:w-auto md:origin-left',
                        whole ? 'scale-100' : 'scale-y-0 md:scale-x-0 md:scale-y-100',
                    )}
                />
                {whole && (
                    <span
                        aria-hidden="true"
                        className="absolute -bottom-1 left-[31px] z-10 size-2 rounded-full bg-current md:top-[29px] md:-right-1 md:bottom-auto md:left-auto"
                    />
                )}
                <span
                    aria-hidden="true"
                    className={cn(
                        'absolute top-1/2 left-[35px] grid size-[22px] -translate-1/2 place-items-center rounded-full border-2 bg-canvas md:top-[33px] md:left-1/2',
                        ring,
                    )}
                >
                    {mark}
                </span>
                <span className="absolute top-1/2 left-[62px] flex -translate-y-1/2 items-center gap-[5px] text-[12px] leading-4 whitespace-nowrap text-fg-2 md:top-0 md:left-1/2 md:-translate-x-1/2 md:translate-y-0">
                    {label}
                </span>
            </div>
            {database}
        </div>
    );
}

export const PrivateNetwork = () => (
    <>
        <Icon name="network" size={14} className="text-fg-muted" />
        Private network
    </>
);

/** One server of the pair. Both heads are as tall, so the line meets their marks. */
export function PairCard({
    role,
    title,
    text,
    aside,
    bad = false,
    label,
    children,
}: {
    role: 'app' | 'database';
    title: ReactNode;
    text: ReactNode;
    aside?: ReactNode;
    bad?: boolean;
    /** Names the card for a screen reader. */
    label: string;
    children: ReactNode;
}) {
    return (
        <section aria-label={label} className={cn('plane min-w-0 overflow-hidden', bad && 'border-danger-line!')}>
            <div
                className={cn(
                    'relative flex h-16 items-center gap-3 px-4',
                    bad
                        ? 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-danger-fg)_13%,transparent),transparent_70%)]'
                        : role === 'app'
                          ? 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-mark)_10%,transparent),transparent_70%)]'
                          : 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-info-fg)_13%,transparent),transparent_70%)]',
                )}
            >
                <IconBox
                    icon={role === 'app' ? 'site' : 'database'}
                    className={bad ? 'text-danger-fg' : role === 'app' ? 'text-accent-fg' : databaseInk}
                />
                <div className="grid min-w-0 flex-1 gap-0.5">
                    <h2 className="-my-1 truncate py-1 text-[14px] leading-5 font-semibold text-fg">{title}</h2>
                    <p className="flex min-w-0 items-center gap-1.5 text-[12px] leading-4 whitespace-nowrap text-fg-muted">
                        {text}
                    </p>
                </div>
                {aside}
            </div>
            {children}
        </section>
    );
}

/** The blue of a database in the pictures of servers. */
export const databaseInk = 'text-info-fg';

function IconBox({ icon, className }: { icon: IconName; className?: string }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'grid size-9 shrink-0 place-items-center rounded-lg border border-line-strong bg-raised',
                className,
            )}
        >
            <Icon name={icon} size={18} />
        </span>
    );
}

export interface ChainPart {
    icon: IconName;
    title: string;
    text: ReactNode;
    /** Without one it is only told, not followed. */
    state?: StepState;
}

/** The parts of the connection in their order, next to each other, or below each other on a phone. */
export function Chain({ parts, quiet = false }: { parts: ChainPart[]; quiet?: boolean }) {
    return (
        <ol className="grid grid-cols-1 gap-5 p-4 pt-3.5 md:grid-cols-4">
            {parts.map(({ icon, title, text, state }, index) => {
                const next = parts[index + 1];
                const done = state === 'ok';
                return (
                    <li
                        key={title}
                        className="relative grid grid-cols-[36px_minmax(0,1fr)] items-start gap-3 md:grid-cols-1 md:content-start md:gap-2.5"
                    >
                        <IconBox
                            icon={icon}
                            className={
                                done
                                    ? 'border-success-line text-success-fg'
                                    : state === 'failed'
                                      ? 'border-danger-line text-danger-fg'
                                      : quiet
                                        ? 'text-fg-muted'
                                        : 'text-accent-fg'
                            }
                        />
                        {next && (
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'absolute top-9 -bottom-5 left-[17.5px] w-px md:-right-5 md:bottom-auto md:left-9 md:w-auto',
                                    done && next.state === 'ok'
                                        ? 'bg-accent-fg md:top-[17px] md:h-0.5'
                                        : 'bg-line-strong md:top-[17.5px] md:h-px',
                                )}
                            />
                        )}
                        <div className="grid min-w-0 gap-px">
                            <h3 className="flex items-center gap-[7px] text-[13px] leading-[18px] font-medium text-fg">
                                {state && <StepIcon state={state} />}
                                {title}
                            </h3>
                            <p className="text-[12px] leading-4 text-fg-muted">{text}</p>
                        </div>
                    </li>
                );
            })}
        </ol>
    );
}
