import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { X } from '@/components/icons';
import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

/** The steps of a removal: the picture first, and the name typed last. */
export function StepOf({ step, of = 2 }: { step: number; of?: number }) {
    return (
        <span className="flex items-center gap-2">
            <span aria-hidden="true" className="flex gap-1">
                {Array.from({ length: of }, (_, index) => index + 1).map((at) => (
                    <i
                        key={at}
                        className={cn(
                            'h-[3px] w-6 rounded-[2px] transition-colors duration-200',
                            at <= step ? 'bg-cell-bad' : 'bg-line-strong/50',
                        )}
                    />
                ))}
            </span>
            Step {step} of {of}:{' '}
            {step === 1 ? 'see what goes' : step === of ? 'confirm the name' : 'choose what visitors see'}
        </span>
    );
}

/** One of the two boxes: what goes, dashed and red, or what stays. */
export function Side({
    title,
    icon,
    mark,
    going = false,
    children,
}: {
    title: string;
    icon: IconName;
    mark?: ReactNode;
    going?: boolean;
    children: ReactNode;
}) {
    return (
        <section
            className={cn(
                'flex min-w-0 flex-col gap-2 rounded-lg border p-3',
                going ? 'border-dashed border-danger-line bg-danger-muted' : 'border-line-strong bg-raised',
            )}
        >
            <h3 className="flex min-h-5 items-center gap-2 text-[12.5px] leading-4 font-semibold text-fg">
                {mark ?? <Icon name={icon} size={16} className="shrink-0 text-fg-2" />}
                {title}
            </h3>
            <ul className="grid gap-1.5">{children}</ul>
        </section>
    );
}

export function Line({ icon, children }: { icon: IconName; children: ReactNode }) {
    return (
        <li className="flex items-start gap-2 text-[12.5px] leading-[18px] text-fg-2">
            <Icon name={icon} size={14} className="mt-0.5 shrink-0 text-fg-muted" />
            <span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
        </li>
    );
}

/** What to know before the removal, above or below the two boxes. */
export function Note({ icon, children }: { icon: IconName; children: ReactNode }) {
    return (
        <div className="flex items-start gap-2.5 rounded-lg border border-attention-line bg-attention-muted p-3 text-[12.5px] leading-5 text-pretty text-fg">
            <Icon name={icon} size={16} className="mt-0.5 shrink-0 text-attention-fg" />
            <div className="min-w-0">{children}</div>
        </div>
    );
}

/** The connection that ends: beside each other a line across, on a phone a line down. */
export function Cut() {
    return (
        <span aria-hidden="true" className="relative grid h-9 place-items-center sm:h-auto">
            <i className="absolute inset-y-0 left-1/2 w-0 border-l-2 border-dashed border-danger-line sm:inset-x-0 sm:inset-y-auto sm:top-1/2 sm:left-0 sm:w-auto sm:border-t-2 sm:border-l-0" />
            <span className="relative grid size-6 place-items-center rounded-full border border-danger-line bg-panel text-danger-fg">
                <X size={12} />
            </span>
        </span>
    );
}
