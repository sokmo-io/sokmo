import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { control } from '@/components/Field';
import { ChevronRight, Minus, Plus } from '@/components/icons';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { nextPhp, phpNumbers, sayPhp, type PhpNumber } from '@/lib/phpValues';

import { UsedPart } from './Used';

export const quietLink =
    'tap-compact rounded-sm text-accent-fg underline-offset-4 hover:underline disabled:text-fg-muted disabled:no-underline pointer-coarse:-my-2.5 pointer-coarse:py-2.5';

/** One value on two lines: its name, what it does, and the control. */
export function PhpRow({
    name,
    ini,
    custom = false,
    field,
    below,
    track,
    children,
}: {
    name: string;
    ini: string;
    /** Somebody chose it. */
    custom?: boolean;
    field: ReactNode;
    below?: ReactNode;
    track?: ReactNode;
    children: ReactNode;
}) {
    return (
        <div className="@container px-4 py-3">
            <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 @min-[38rem]:grid-cols-[168px_minmax(0,1fr)_176px] @min-[38rem]:gap-x-5">
                <h3 className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[13px] leading-5 font-medium text-fg">
                    {name}
                    {custom && (
                        <span className="rounded-full bg-raised px-1.5 text-[10.5px] leading-4 font-medium text-fg-2">
                            Custom
                        </span>
                    )}
                </h3>
                <div className="flex justify-end @min-[38rem]:order-3">{field}</div>
                <code className="self-start text-[11px] leading-4 text-fg-muted [overflow-wrap:anywhere] max-sm:hidden @min-[38rem]:order-4">
                    {ini}
                </code>
                <div className="min-h-4 self-start text-right text-[11.5px] leading-4 text-fg-muted max-sm:col-span-2 max-sm:empty:hidden @min-[38rem]:order-6">
                    {below}
                </div>
                {track && <div className="col-span-2 @min-[38rem]:order-2 @min-[38rem]:col-span-1">{track}</div>}
                <div
                    className={cn(
                        'col-span-2 self-start text-[11.5px] leading-4 text-fg-muted @min-[38rem]:col-span-1',
                        track ? '@min-[38rem]:order-5' : '@min-[38rem]:order-2 @min-[38rem]:self-center',
                    )}
                >
                    {children}
                </div>
            </div>
        </div>
    );
}

interface NumberRow {
    of: PhpNumber;
    value: number;
    saved: number;
    usual: number;
    limits: [number, number];
    /** The most that fits the server beside the other value. */
    fits?: number;
    tooMuch?: boolean;
    /** The most that was really used, in the unit of the value. */
    used?: number;
    /** A request ran into the limit. */
    stopped?: boolean;
    /** What really happened, in words. It stands in place of what the value does. */
    happened?: ReactNode;
    onChange: (value: number) => void;
    /** What the value does to the server, shown in the sheet of a phone. */
    picture?: ReactNode;
    children: ReactNode;
}

export function PhpNumberRow(props: NumberRow) {
    return useRoomy() ? <WideRow {...props} /> : <PhoneRow {...props} />;
}

/** What fits, on the steps of the value. */
const fitting = ({ of, fits, limits }: NumberRow) => {
    if (fits === undefined || fits < limits[0]) return null;
    const { step } = phpNumbers[of];
    return sayPhp(of, Math.min(limits[1], Math.floor(fits / step) * step || fits));
};

/** On a phone the values are a short list, and each opens a sheet with room for the thumb. */
function PhoneRow(row: NumberRow) {
    const { of, value, saved, usual, limits, fits, tooMuch = false, used, stopped, happened, onChange, picture } = row;
    const { children } = row;
    const { name, ini } = phpNumbers[of];
    const [open, setOpen] = useState(false);
    const room = fitting(row);
    const close = () => setOpen(false);
    return (
        <div>
            <button
                type="button"
                aria-haspopup="dialog"
                onClick={() => setOpen(true)}
                className="focus-inset flex w-full items-center gap-3 px-4 py-3 text-left transition-colors duration-[120ms] active:bg-hover disabled:cursor-default"
            >
                <span className="min-w-0 flex-1">
                    <span className="block text-[14px] leading-5 font-medium text-fg">{name}</span>
                    <span className="block text-[12px] leading-4 text-pretty text-fg-muted">
                        {happened ?? children}
                    </span>
                </span>
                <span className="shrink-0 text-right">
                    <span className={cn('num block text-[15px] leading-5 text-fg', tooMuch && 'text-attention-fg')}>
                        {sayPhp(of, value)}
                    </span>
                    {(value !== saved || value !== usual) && (
                        <span className="block text-[11.5px] leading-4 text-fg-muted">
                            {value !== saved ? `was ${sayPhp(of, saved)}` : 'Custom'}
                        </span>
                    )}
                </span>
                <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
            </button>
            <Dialog open={open} onClose={close} title={name} description={children}>
                <div className="flex flex-col gap-4">
                    <Amount of={of} value={value} limits={limits} onChange={onChange} large />
                    <div>
                        <Track {...{ of, value, saved, limits, fits, tooMuch, used, stopped, onChange }} />
                        {happened && <p className="mb-1 text-[12.5px] leading-[18px] text-fg-2">{happened}</p>}
                        <p className="flex flex-wrap justify-between gap-x-3 text-[12px] leading-4 text-fg-muted">
                            <code className="[overflow-wrap:anywhere]">{ini}</code>
                            {room && (
                                <span className={cn(tooMuch && 'text-attention-fg')}>
                                    fits up to <span className="num">{room}</span>
                                </span>
                            )}
                        </p>
                    </div>
                    {picture}
                    <div className="flex items-center justify-between gap-2">
                        {value !== saved ? (
                            <Button variant="default" onClick={() => onChange(saved)}>
                                Back to {sayPhp(of, saved)}
                            </Button>
                        ) : value !== usual ? (
                            <Button variant="default" onClick={() => onChange(usual)}>
                                Default {sayPhp(of, usual)}
                            </Button>
                        ) : (
                            <span />
                        )}
                        <Button onClick={close} data-autofocus>
                            Done
                        </Button>
                    </div>
                </div>
            </Dialog>
        </div>
    );
}

function WideRow(row: NumberRow) {
    const { of, value, saved, usual, limits, fits, tooMuch = false, used, stopped, happened, onChange, children } = row;
    const { name, ini } = phpNumbers[of];
    const room = fitting(row);
    return (
        <PhpRow
            name={name}
            ini={ini}
            custom={value !== usual && value === saved}
            field={<Amount of={of} value={value} limits={limits} onChange={onChange} />}
            below={
                value !== saved ? (
                    <>
                        was {sayPhp(of, saved)} ·{' '}
                        <button type="button" className={quietLink} onClick={() => onChange(saved)}>
                            Undo<span className="sr-only"> {name}</span>
                        </button>
                    </>
                ) : (
                    value !== usual && (
                        <button type="button" className={quietLink} onClick={() => onChange(usual)}>
                            Back to {sayPhp(of, usual)}
                        </button>
                    )
                )
            }
            track={
                <Track
                    of={of}
                    value={value}
                    saved={saved}
                    limits={limits}
                    fits={fits}
                    tooMuch={tooMuch}
                    used={used}
                    stopped={stopped}
                    onChange={onChange}
                />
            }
        >
            <span className="flex flex-wrap justify-between gap-x-3">
                <span>{happened ?? children}</span>
                {room && (
                    <span className={cn('whitespace-nowrap', tooMuch && 'text-attention-fg')}>
                        fits up to <span className="num">{room}</span>
                    </span>
                )}
            </span>
        </PhpRow>
    );
}

/**
 * What is allowed and what cannot fit, on one line. The handle is the value. Each line is three times the running
 * value long, so the handles of all rows stand below each other.
 */
function Track({
    of,
    value,
    saved,
    limits: [least, most],
    fits,
    tooMuch,
    used,
    stopped = false,
    onChange,
}: {
    of: PhpNumber;
    value: number;
    saved: number;
    limits: [number, number];
    fits?: number;
    tooMuch: boolean;
    used?: number;
    stopped?: boolean;
    onChange: (value: number) => void;
}) {
    const { name, step } = phpNumbers[of];
    const top = Math.min(most, value > saved * 3 ? value * 1.25 : saved * 3);
    const at = (amount: number) => `${Math.min(100, (amount / top) * 100)}%`;
    const over = fits !== undefined && value > fits;
    return (
        <div className="relative h-8 max-lg:h-11 pointer-coarse:h-11">
            <div className="absolute inset-x-0 top-1/2 h-2 -translate-y-1/2 overflow-hidden rounded-[3px] bg-line-muted light:bg-raised">
                {fits !== undefined && fits < top && (
                    <i className="php-no-room php-follow absolute inset-y-0 right-0" style={{ left: at(fits) }} />
                )}
                <i
                    className="php-follow absolute inset-y-0 left-0 bg-cell-quiet"
                    style={{ width: at(over ? fits : value) }}
                />
                {(used || stopped) && (
                    <UsedPart width={at(stopped ? saved : Math.min(used ?? 0, top))} stopped={stopped} />
                )}
                {over && (
                    <i
                        className={cn('php-follow absolute inset-y-0', tooMuch ? 'bg-cell-warn' : 'bg-cell-neutral')}
                        style={{ left: at(fits), width: `calc(${at(value)} - ${at(fits)})` }}
                    />
                )}
            </div>
            <input
                type="range"
                className="php-handle"
                min={0}
                max={top}
                step={step}
                value={value}
                aria-label={name}
                aria-valuetext={sayPhp(of, value)}
                onChange={(event) => onChange(Math.max(least, Number(event.target.value)))}
            />
        </div>
    );
}

function Amount({
    of,
    value,
    limits,
    onChange,
    large = false,
}: {
    of: PhpNumber;
    value: number;
    limits: [number, number];
    onChange: (value: number) => void;
    /** As wide as the sheet, for the thumb. */
    large?: boolean;
}) {
    const { name, unit } = phpNumbers[of];
    const [least, most] = limits;
    const [text, setText] = useState<string | null>(null);
    const shown = text ?? formatNumber(value);
    const typed = text === null ? value : Number(text.replaceAll(/\D/g, ''));
    const wrong = typed < least || typed > most;
    const button = cn(
        'focus-inset grid shrink-0 place-items-center text-fg-2 transition-colors duration-[120ms] hover:bg-hover hover:text-fg disabled:opacity-40',
        large ? 'w-18 active:bg-hover' : 'w-8 pointer-coarse:w-11',
    );
    return (
        <span
            className={cn(
                control,
                'flex items-stretch overflow-hidden p-0! has-[input:focus-visible]:border-accent-line',
                large ? 'h-14 w-full!' : 'w-44!',
                wrong && 'border-danger-line!',
            )}
        >
            <button
                type="button"
                className={button}
                aria-label={`Less: ${name}`}
                disabled={value <= least}
                onClick={() => onChange(nextPhp(of, value, false, limits))}
            >
                <Minus size={large ? 20 : 14} />
            </button>
            <span className="flex min-w-0 flex-1 items-center justify-center gap-1 border-x border-line">
                <input
                    inputMode="numeric"
                    aria-label={unit ? `${name}, ${unit}` : name}
                    aria-invalid={wrong || undefined}
                    title={`${sayPhp(of, least)} to ${sayPhp(of, most)}`}
                    value={shown}
                    onChange={({ target }) => {
                        setText(target.value);
                        const number = Number(target.value.replaceAll(/\D/g, ''));
                        if (number >= least && number <= most) onChange(number);
                    }}
                    onBlur={() => {
                        if (wrong && typed > 0) onChange(Math.max(least, Math.min(most, typed)));
                        setText(null);
                    }}
                    style={{ width: `${shown.length + 0.5}ch` }}
                    className={cn(
                        'num bg-transparent text-right text-fg outline-none',
                        large ? 'text-[24px]!' : 'text-[13px]',
                    )}
                />
                {unit && <span className={cn('text-fg-muted', large ? 'text-[15px]' : 'text-[11.5px]')}>{unit}</span>}
            </span>
            <button
                type="button"
                className={button}
                aria-label={`More: ${name}`}
                disabled={value >= most}
                onClick={() => onChange(nextPhp(of, value, true, limits))}
            >
                <Plus size={large ? 20 : 14} />
            </button>
        </span>
    );
}
