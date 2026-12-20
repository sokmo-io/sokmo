import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { Button } from './Button';

interface ActionBarProps {
    children: ReactNode;
    cancel?: string | (() => void);
    busy?: boolean;
    sticky?: boolean;
    focusCancel?: boolean;
    className?: string;
}

export function ActionBar({ children, cancel, busy, sticky, focusCancel, className }: ActionBarProps) {
    return (
        <div
            className={cn(
                'action-bar flex w-full sm:flex-wrap items-center justify-end gap-2',
                sticky &&
                    'sticky bottom-0 z-10 rounded-b-lg border-t border-line bg-panel px-4 py-3 pb-[max(.75rem,env(safe-area-inset-bottom))]',
                className,
            )}
        >
            {typeof cancel === 'string' ? (
                busy ? (
                    <Button variant="default" disabled>
                        Cancel
                    </Button>
                ) : (
                    <Button href={cancel} variant="default">
                        Cancel
                    </Button>
                )
            ) : (
                cancel && (
                    <Button
                        variant="default"
                        onClick={cancel}
                        disabled={busy}
                        data-autofocus={focusCancel || undefined}
                    >
                        Cancel
                    </Button>
                )
            )}
            {children}
        </div>
    );
}
