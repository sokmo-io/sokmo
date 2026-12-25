import { Minus, Plus } from '@/components/icons';
import { Tip } from '@/components/Tip';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { stepFrom } from '@/lib/protection';

/** − 5 +, from one step of a limit to the next. A button at its end keeps the focus, so it is not `disabled`. */
export function LimitStepper({
    label,
    value,
    steps,
    least = steps[0],
    disabled,
    large = false,
    first = false,
    say = formatNumber,
    onChange,
}: {
    /** What it sets, such as "Sign-in tries in a minute". */
    label: string;
    value: number;
    steps: number[];
    /** No step below this one. */
    least?: number;
    disabled?: boolean;
    /** As wide as a sheet, for the thumb. */
    large?: boolean;
    /** In a dialog: "+" has the focus at first. A tip would open with it and cover the buttons, so there is none. */
    first?: boolean;
    /** The value with its unit. */
    say?: (value: number) => string;
    onChange: (value: number) => void;
}) {
    const button = cn(
        'focus-inset grid h-full shrink-0 place-items-center text-fg-2 transition-colors duration-[120ms] hover:bg-control-hover hover:text-fg disabled:cursor-not-allowed disabled:opacity-50 aria-disabled:cursor-not-allowed aria-disabled:opacity-40',
        large ? 'w-18' : 'w-8 pointer-coarse:w-11',
    );
    const step = (up: boolean) => {
        const next = stepFrom(steps, value, up);
        if (next >= least) onChange(next);
    };
    const end = (up: boolean) => (up ? value >= (steps.at(-1) ?? value) : value <= least);
    const side = (up: boolean) => {
        const Mark = up ? Plus : Minus;
        const word = up ? 'Higher' : 'Lower';
        const press = (
            <button
                type="button"
                aria-label={`${word}: ${label}`}
                data-autofocus={(first && up) || undefined}
                disabled={disabled}
                aria-disabled={end(up) || undefined}
                onClick={() => step(up)}
                className={button}
            >
                <Mark size={large ? 20 : 14} aria-hidden="true" />
            </button>
        );
        return first ? press : <Tip text={word}>{press}</Tip>;
    };
    return (
        <div
            role="group"
            aria-label={label}
            data-tall={large || undefined}
            className={cn(
                'flex items-stretch overflow-hidden rounded-md border border-line-strong/80 bg-control',
                large ? 'h-14 w-full' : 'h-8 w-fit shrink-0 pointer-coarse:h-[46px]',
            )}
        >
            {side(false)}
            <output
                aria-live="polite"
                className={cn(
                    'num grid flex-1 place-items-center border-x border-line px-2 font-medium',
                    large ? 'text-[20px]' : 'min-w-[46px] text-[13px] whitespace-nowrap',
                )}
            >
                {say(value)}
            </output>
            {side(true)}
        </div>
    );
}

/** Where a limit stands among its steps. What lies behind it is refused. */
export function LimitBar({ value, steps, className }: { value: number; steps: number[]; className?: string }) {
    const at = steps.findIndex((step) => step >= value);
    const left = 8 + (Math.max(0, at === -1 ? steps.length - 1 : at) / Math.max(1, steps.length - 1)) * 84;
    // The whole layer moves, so that nothing has to be laid out again.
    const move = {
        className: 'absolute inset-0 transition-transform duration-200 ease-out motion-reduce:transition-none',
        style: { transform: `translateX(${left}%)` },
    };
    return (
        <span aria-hidden="true" className={cn('relative block h-3.5', className)}>
            <span className="absolute inset-x-0 top-1 h-1.5 overflow-hidden rounded-full bg-line">
                <span {...move}>
                    <i className="absolute inset-0 bg-panel bg-[repeating-linear-gradient(115deg,var(--color-fg-subtle)_0_2px,transparent_2px_6px)] opacity-75" />
                </span>
            </span>
            <span className="absolute inset-0 overflow-hidden">
                <span {...move}>
                    <i className="absolute inset-y-0 left-0 w-[3px] rounded-[2px] bg-fg" />
                </span>
            </span>
        </span>
    );
}
