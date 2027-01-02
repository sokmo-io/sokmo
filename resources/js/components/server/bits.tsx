import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';

import { CommandBox } from '@/components/CommandBox';
import { Banner } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import type { IconName } from '@/lib/status';

/** A disclosure row that reads like a box header, with a turning chevron. With an icon the chevron stands at the end. */
export function Summary({ icon, children }: { icon?: IconName; children: ReactNode }) {
    const chevron = (
        <ChevronRight
            size={14}
            aria-hidden="true"
            className="ui-chevron shrink-0 text-fg-subtle group-open:rotate-90"
        />
    );
    return (
        <summary
            className={cn(
                'focus-inset flex min-h-11 cursor-pointer list-none items-center gap-2 rounded-lg px-4 py-2 text-ui font-medium text-fg-2 hover:bg-hover hover:text-fg [&::-webkit-details-marker]:hidden',
                icon && 'gap-3',
            )}
        >
            {icon ? <Icon name={icon} size={16} className="text-fg-muted" /> : chevron}
            {icon ? <span className="min-w-0 flex-1">{children}</span> : children}
            {icon && chevron}
        </summary>
    );
}

export function InlineCode({ children }: { children: ReactNode }) {
    return (
        <code className="rounded-sm border border-line bg-subtle px-1 py-px font-mono text-[11.5px] text-fg [overflow-wrap:anywhere]">
            {children}
        </code>
    );
}

/** What someone without owner or admin rights sees in place of a hidden action. */
export function ReadOnlyNote({ children }: { children: ReactNode }) {
    return (
        <Banner tone="info" className="w-full">
            {children}
        </Banner>
    );
}

export function PublicKey({ value }: { value: string }) {
    return <CommandBox value={value.trim()} label="Copy key" />;
}

/** A label and its value on one row of a panel, with the fix for it at the end of the row. */
export function InfoRow({
    label,
    children,
    action,
    tall = false,
}: {
    label: string;
    children: ReactNode;
    action?: ReactNode;
    /** The value has several lines: the label stands at its top, and above it on a phone. */
    tall?: boolean;
}) {
    return (
        // Else one line on every width: label, value, and the fix button at the end (it wraps under when it must).
        <div
            className={cn(
                'flex min-h-11 px-4 py-2 transition-colors duration-100 hover:bg-hover sm:min-h-12 sm:gap-4',
                tall ? 'flex-col gap-1 sm:flex-row' : 'items-center gap-3',
            )}
        >
            <dt className={cn('w-20 shrink-0 text-[12.5px] text-fg-muted sm:w-28', tall && 'pt-1 sm:pt-1.5')}>
                {label}
            </dt>
            <dd className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-x-4 gap-y-2 text-[13px]">
                <span className="min-w-0">{children}</span>
                {action && <span className="ml-auto">{action}</span>}
            </dd>
        </div>
    );
}
