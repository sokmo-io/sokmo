import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { Card, CardHeader } from '@/components/Card';
import type { IconSource } from '@/components/Icon';

interface FormLayoutProps {
    children: ReactNode;
    aside: ReactNode;
    asideAt?: 'xl' | '2xl';
    /** When stacked (narrow screens), show the aside above the form: for pages where the list is what you came for. */
    asideFirst?: boolean;
}

export function FormLayout({ children, aside, asideAt = 'xl', asideFirst = false }: FormLayoutProps) {
    return (
        <div
            className={cn(
                'grid min-w-0 grid-cols-1 items-start',
                Boolean(aside) &&
                    (asideAt === '2xl'
                        ? 'gap-3.5 2xl:grid-cols-[minmax(0,1fr)_21rem] 2xl:gap-6'
                        : 'gap-4 xl:grid-cols-[minmax(0,1.75fr)_minmax(19rem,1fr)] xl:gap-6'),
            )}
        >
            <div className="flex min-w-0 flex-col gap-3.5">{children}</div>
            {aside && (
                <aside
                    className={cn(
                        'flex min-w-0 gap-3.5 text-ui text-fg-muted [overflow-wrap:anywhere]',
                        asideFirst && (asideAt === '2xl' ? 'max-2xl:order-first' : 'max-xl:order-first'),
                        asideAt === '2xl'
                            ? 'max-2xl:flex-wrap max-2xl:*:flex-[1_1_19rem] 2xl:sticky 2xl:top-17 2xl:flex-col'
                            : 'flex-col xl:sticky xl:top-17',
                    )}
                >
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
            <div className="grid min-w-0 grid-cols-1 gap-3 p-4 text-[12.5px] leading-relaxed text-fg-muted [&_p]:prose-width">
                {children}
            </div>
        </Card>
    );
}
