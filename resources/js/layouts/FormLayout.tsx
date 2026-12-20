import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { Card, CardHeader } from '@/components/Card';
import type { IconSource } from '@/components/Icon';

export function FormLayout({ children, aside }: { children: ReactNode; aside: ReactNode }) {
    return (
        <div
            className={cn(
                'grid min-w-0 grid-cols-1 items-start gap-4 xl:gap-6',
                Boolean(aside) && 'xl:grid-cols-[minmax(0,1.75fr)_minmax(19rem,1fr)]',
            )}
        >
            <div className="flex min-w-0 flex-col gap-3.5">{children}</div>
            {aside && (
                <aside className="flex min-w-0 flex-col gap-3.5 text-ui text-fg-muted [overflow-wrap:anywhere] xl:sticky xl:top-17">
                    {aside}
                </aside>
            )}
        </div>
    );
}

export function Context({ icon, title, children }: { icon: IconSource; title: string; children: ReactNode }) {
    return (
        <Card>
            <CardHeader icon={icon} title={title} />
            <div className="grid min-w-0 grid-cols-1 gap-3 p-4 text-[12.5px] leading-relaxed text-fg-muted">
                {children}
            </div>
        </Card>
    );
}
