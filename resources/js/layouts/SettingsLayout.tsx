import { createContext, useContext, type ReactNode } from 'react';

import { PageHeader } from '@/components/PageHeader';
import { SettingsNav } from '@/components/SettingsNav';

export const SettingsBackLink = createContext<{
    href: string;
    label: string;
    scroll: number;
    workspace: string | null;
} | null>(null);

export function SettingsLayout({
    title,
    description,
    children,
}: {
    title: string;
    description?: ReactNode;
    children: ReactNode;
}) {
    const backLink = useContext(SettingsBackLink);
    // On phones the order reads header, section picker, content; on wide
    // screens the submenu sits in its own column beside both. The header row
    // stays its own height: a tall submenu stretches the content row instead.
    const column = 'w-full min-w-0 max-w-3xl 2xl:max-w-[70rem] lg:col-start-2';
    return (
        <div className="grid min-w-0 grid-cols-1 items-start gap-x-6 gap-y-3.5 lg:grid-cols-[13rem_minmax(0,1fr)] lg:grid-rows-[auto_1fr] xl:gap-x-8">
            <div className={column}>
                <PageHeader
                    title={title}
                    description={description}
                    crumbs={[{ label: 'Settings' }, { label: title }]}
                    backLink={backLink ?? { href: '/', label: 'Overview' }}
                />
            </div>
            <div className="min-w-0 lg:col-start-1 lg:row-span-2 lg:row-start-1 lg:self-stretch">
                <SettingsNav />
            </div>
            <div className={column + ' flex flex-col gap-3.5'}>{children}</div>
        </div>
    );
}
