import type { ReactNode } from 'react';

import { StepIcon, type StepState } from '@/components/Steps';

const stateLabel: Partial<Record<StepState, string>> = {
    ok: 'Done',
    running: 'Running',
    failed: 'Failed',
    pending: 'To do',
};

/** One line of the list before the first deploy. */
export function Step({
    state,
    title,
    action,
    children,
}: {
    state: StepState;
    title: string;
    action?: ReactNode;
    children?: ReactNode;
}) {
    return (
        <li className="flex flex-wrap items-start gap-x-3 gap-y-2 px-4 py-3">
            <StepIcon state={state} className="mt-[3px]" />
            <div className="min-w-0 flex-[1_1_16rem] text-ui">
                <h3 className="font-medium text-fg">
                    {title}
                    <span className="sr-only">: {stateLabel[state]}</span>
                </h3>
                {children && <div className="text-fg-muted [overflow-wrap:anywhere]">{children}</div>}
            </div>
            {action && <div className="ml-auto flex flex-wrap justify-end gap-2 empty:hidden">{action}</div>}
        </li>
    );
}
