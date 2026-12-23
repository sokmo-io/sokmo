import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Alert, Check, CircleDashed, Minus } from '@/components/icons';
import { PartMark, partName, RuntimeMark } from '@/components/icons/Chips';
import { Skeleton } from '@/components/Skeleton';
import { cn } from '@/lib/cn';
import {
    lookedFor,
    phpBlocked,
    phpReason,
    type AppKind,
    type Finding,
    type Part,
    type PhpFindings,
    type Project,
} from '@/lib/findings';
import type { Runtime } from '@/types/models';

const marks = {
    found: { icon: Check, word: 'Found', tint: 'text-success-fg' },
    guessed: { icon: CircleDashed, word: 'Guess', tint: 'text-attention-fg' },
    not_found: { icon: Minus, word: 'Not found', tint: 'text-fg-muted' },
    yours: { icon: Check, word: 'You chose this', tint: 'text-accent-fg' },
};

const cell = 'grid grid-cols-[1rem_minmax(0,1fr)] content-start gap-x-3 border-t border-line px-4 py-3';

/** Two columns where they fit. The keys get a whole row, and so does the last one without a neighbour. */
export function wide(rows: Finding[], index: number) {
    const paired = rows.filter((one) => one.id !== 'keys').length;
    return rows[index].id === 'keys' || (paired % 2 === 1 && index === paired - 1);
}

/** One answer of the card. `field` takes the place of the value while a person changes it. */
export function FindingCell({
    finding,
    runtime,
    chosen = false,
    whole = false,
    field,
    action,
}: {
    finding: Finding;
    runtime?: Runtime;
    /** A person chose this value, so no file says it. */
    chosen?: boolean;
    /** Takes both columns. */
    whole?: boolean;
    field?: ReactNode;
    action?: ReactNode;
}) {
    const certainty = chosen ? 'yours' : finding.certainty;
    const { icon: Mark, word, tint } = marks[certainty];
    return (
        <li className={cn(cell, whole && 'sm:col-span-2')}>
            <Mark size={16} aria-hidden="true" className={cn('shrink-0', tint)} />
            <div className="grid min-w-0 content-start gap-1">
                <div className="flex min-h-4 items-center justify-between gap-3">
                    <span className="text-xs leading-4 text-fg-muted">{finding.label}</span>
                    {action && <div className="-my-2 -mr-2 shrink-0">{action}</div>}
                </div>
                {field || (
                    <p className="text-[13px] leading-5 [overflow-wrap:anywhere] text-fg">
                        {runtime && (
                            <span className="mr-1.5 inline-block align-[-3px]">
                                <RuntimeMark runtime={runtime} />
                            </span>
                        )}
                        <span className="mr-2 font-medium">{finding.value}</span>
                        <span className={certainty === 'found' ? 'sr-only' : cn('mr-2 text-xs', tint)}>
                            {(!chosen && finding.word) || word}
                        </span>
                        {finding.file && !chosen && <code className="text-[11.5px] text-fg-muted">{finding.file}</code>}
                    </p>
                )}
                {finding.note && <p className="prose-width text-xs leading-relaxed text-fg-muted">{finding.note}</p>}
            </div>
        </li>
    );
}

const states: Partial<Record<PhpFindings['choices'][number]['state'], string>> = {
    security_only: 'security fixes only',
    ended: 'no longer supported',
};

const chip = 'inline-flex min-h-7 items-center gap-1.5 rounded-md border px-2 text-xs leading-4';

/** The PHP version of a new site, the suggested one first chosen, and why. */
export function PhpField({
    php,
    value,
    onChange,
    error,
}: {
    php: PhpFindings;
    value: string | null;
    onChange: (version: string) => void;
    error?: string;
}) {
    return (
        <div className="grid gap-1.5">
            <p id="php-version" className="flex min-h-4 items-center gap-1.5 text-[12.5px] font-medium text-fg">
                <PartMark part="php" size={16} />
                PHP version
            </p>
            <PhpVersions php={php} value={value} onChange={onChange} />
            {error ? (
                <p role="alert" className="text-xs leading-relaxed text-danger-fg">
                    {error}
                </p>
            ) : (
                <p className="prose-width text-xs leading-relaxed text-fg-muted">
                    {php.suggested && value !== php.suggested && `Sokmo suggests ${php.suggested}. `}
                    {[phpReason(php), ...phpBlocked(php)].join(' ')}
                </p>
            )}
        </div>
    );
}

/** The PHP versions of Sokmo in a row. */
function PhpVersions({
    php,
    value,
    onChange,
}: {
    php: PhpFindings;
    value: string | null;
    onChange: (version: string) => void;
}) {
    return (
        <div role="radiogroup" aria-labelledby="php-version" className="flex flex-wrap gap-1.5 py-0.5">
            {php.choices.map(({ version, state, allowed }) => {
                const usable = allowed && state !== 'ended';
                const mark = !usable ? null : version === php.suggested ? 'suggested' : state === 'new' ? 'new' : null;
                const note = !allowed ? 'does not fit' : states[state];
                const look = cn(
                    chip,
                    !usable
                        ? 'border-transparent text-fg-muted'
                        : version === value
                          ? 'border-accent-line bg-accent-muted text-fg'
                          : 'border-line text-fg-2',
                );
                return (
                    <label
                        key={version}
                        className={cn(
                            look,
                            'has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring) h-7 pointer-coarse:h-9',
                            usable ? 'cursor-pointer' : 'cursor-not-allowed',
                        )}
                    >
                        <input
                            type="radio"
                            name="php_version"
                            value={version}
                            checked={version === value}
                            disabled={!usable}
                            onChange={() => onChange(version)}
                            className="sr-only"
                        />
                        <span className={cn('font-medium', !usable && 'line-through')}>{version}</span>
                        {mark ? (
                            <ChoiceBadge mark={mark} className="-mr-0.5" />
                        ) : (
                            note && <span className={cn(!allowed && 'sr-only')}>{note}</span>
                        )}
                    </label>
                );
            })}
        </div>
    );
}

const picture = 'grid gap-3 border-t border-line px-4 pt-4 pb-3';

/** The app: its logo and version, then a mark for each thing it is made of. */
export function AppPicture({
    runtime,
    kind,
    name,
    parts,
}: {
    runtime: Runtime;
    kind: AppKind;
    name: string;
    parts: Part[];
}) {
    return (
        <div className={picture}>
            <p className="flex items-center gap-3 text-[17px] leading-7 font-semibold tracking-[-0.01em] text-fg">
                <PartMark part={kind === 'laravel_php' ? 'laravel' : runtime} size={26} />
                <span className="min-w-0 [overflow-wrap:anywhere]">{name}</span>
            </p>
            {parts.length > 0 && (
                <ul aria-label="Made of" className="flex flex-wrap gap-1.5">
                    {parts.map(({ id, guess }, index) => (
                        <li
                            key={id}
                            // One after another, and all within a quarter of a second.
                            style={{ animationDelay: `${Math.min(index * 35, 210)}ms` }}
                            className={cn(
                                chip,
                                'animate-[cell-in_200ms_var(--ease-out)_backwards] text-fg',
                                guess ? 'border-dashed border-line-strong' : 'border-line bg-subtle',
                            )}
                        >
                            <PartMark part={id} />
                            {partName(id)}
                            {guess && <span className="text-attention-fg">guess</span>}
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}

/** The last line of the card. It is there from the start, so the form below does not move. */
export function CardFoot({ action, children }: { action?: ReactNode; children?: ReactNode }) {
    return (
        <div className="flex min-h-11 items-center justify-between gap-3 border-t border-line px-4 py-1.5 text-xs text-fg-muted">
            <span role="status" className="flex min-w-0 items-center gap-2 leading-4 [overflow-wrap:anywhere]">
                {children}
            </span>
            {action && <span className="shrink-0">{action}</span>}
        </div>
    );
}

/** One thing that a person has to know or do. */
export function Need({ action, children }: { action?: ReactNode; children: ReactNode }) {
    return (
        <li className="flex items-start gap-2.5 border-t border-line px-4 py-2.5 text-xs leading-5 text-fg-2">
            <Alert size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-attention-fg" />
            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{children}</span>
            {action && <span className="-my-[3px] shrink-0">{action}</span>}
        </li>
    );
}

/** As tall as the picture of most apps, which comes in its place. After a while a person can stop waiting. */
export function FindingsLoading({ byHand }: { byHand: () => void }) {
    const [slow, setSlow] = useState(false);
    useEffect(() => {
        const timer = window.setTimeout(() => setSlow(true), 4000);
        return () => window.clearTimeout(timer);
    }, []);
    return (
        <>
            <div aria-hidden="true" className={picture}>
                <div className="flex h-7 items-center gap-3 text-[17px]">
                    <Skeleton className="size-[26px] shrink-0" />
                    <Skeleton className="w-44" />
                </div>
                <div className="flex flex-wrap gap-1.5">
                    {[74, 65, 107, 78, 97].map((width) => (
                        <span
                            key={width}
                            style={{ width }}
                            className="grid h-7 items-center rounded-md border border-line px-2 text-xs"
                        >
                            <Skeleton className="w-full" />
                        </span>
                    ))}
                </div>
            </div>
            <CardFoot
                action={
                    slow && (
                        <Button variant="default" size="sm" onClick={byHand}>
                            Fill it in yourself
                        </Button>
                    )
                }
            >
                {slow ? 'This takes longer than usual.' : 'Reading the repository…'}
            </CardFoot>
        </>
    );
}

const met = {
    lacking: { icon: CircleDashed, tint: 'text-attention-fg' },
    unread: { icon: Alert, tint: 'text-attention-fg' },
    missing: { icon: Minus, tint: 'text-fg-muted' },
};

/** The files that say what an app is, and what Sokmo met in their place. */
export function LookedFor({ project }: { project: Project | null | undefined }) {
    return (
        <ul className="grid gap-1.5 sm:grid-cols-3">
            {lookedFor(project).map(({ runtime, file, state, text }) => {
                const { icon: Mark, tint } = met[state];
                return (
                    <li
                        key={file}
                        className="flex min-w-0 items-center gap-2.5 rounded-md border border-line px-2.5 py-2"
                    >
                        <RuntimeMark runtime={runtime} size={20} />
                        <span className="grid min-w-0 gap-0.5 text-xs leading-4">
                            <code className="text-fg">{file}</code>
                            <span className="flex items-start gap-1 text-fg-muted">
                                <Mark size={12} aria-hidden="true" className={cn('mt-0.5 shrink-0', tint)} />
                                <span className="min-w-0 [overflow-wrap:anywhere]">{text}</span>
                            </span>
                        </span>
                    </li>
                );
            })}
        </ul>
    );
}
