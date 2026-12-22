import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Check, CircleDashed, Minus } from '@/components/icons';
import { RuntimeMark } from '@/components/icons/Chips';
import { Picker } from '@/components/Picker';
import { Skeleton } from '@/components/Skeleton';
import { cn } from '@/lib/cn';
import type { Finding, PhpFindings } from '@/lib/findings';
import type { Runtime } from '@/types/models';

const marks = {
    found: { icon: Check, word: 'Found', tint: 'text-success-fg' },
    guessed: { icon: CircleDashed, word: 'Guess', tint: 'text-attention-fg' },
    suggested: { icon: Check, word: 'Suggested', tint: 'text-accent-fg' },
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

const states: Record<PhpFindings['choices'][number]['state'], string | undefined> = {
    new: 'New. Some extensions may not work yet',
    suggested: undefined,
    supported: undefined,
    security_only: 'Security fixes only',
    ended: 'No longer supported',
};

/** The PHP versions of Sokmo, with one suggested and those that do not fit switched off. */
export function phpOptions(php: PhpFindings) {
    return php.choices.map(({ version, state, allowed }) => ({
        value: version,
        label: `PHP ${version}`,
        hint: !allowed ? 'Your app does not accept it' : version === php.suggested ? 'Suggested' : states[state],
        disabled: !allowed || state === 'ended',
    }));
}

export function PhpVersionPicker({
    php,
    value,
    onChange,
}: {
    php: PhpFindings;
    value: string | null;
    onChange: (version: string) => void;
}) {
    return (
        <Picker
            label="PHP version"
            value={value}
            placeholder="Choose a version"
            options={phpOptions(php)}
            onChange={onChange}
            className="sm:max-w-60"
        />
    );
}

/** As many lines as most apps have. After a while a person can stop waiting. */
export function FindingsLoading({ byHand }: { byHand: () => void }) {
    const [slow, setSlow] = useState(false);
    useEffect(() => {
        const timer = window.setTimeout(() => setSlow(true), 4000);
        return () => window.clearTimeout(timer);
    }, []);
    return (
        <>
            <div role="status" className="grid sm:grid-cols-2">
                <span className="sr-only">Reading the repository…</span>
                {['w-36', 'w-24', 'w-28', 'w-40', 'w-20', 'w-24', 'w-32', 'w-28'].map((width, index) => (
                    <div key={index} className={cell}>
                        <span aria-hidden="true" />
                        <span className="text-xs leading-4">
                            <Skeleton className="w-14" />
                        </span>
                        <span className="col-start-2 mt-1 text-[13px] leading-5">
                            <Skeleton className={width} />
                        </span>
                    </div>
                ))}
            </div>
            {slow && (
                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line px-4 py-3 text-xs text-fg-muted">
                    This takes longer than usual.
                    <Button variant="default" size="sm" onClick={byHand}>
                        Fill it in yourself
                    </Button>
                </div>
            )}
        </>
    );
}
