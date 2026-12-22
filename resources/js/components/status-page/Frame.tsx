import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

/** The controls in a narrow column, and the page itself in the room that is left. */
export function Frame({ children, preview, showing }: { children: ReactNode; preview: ReactNode; showing?: boolean }) {
    return (
        <div className="@container">
            <div className="grid min-w-0 grid-cols-1 items-start gap-4 @min-[54rem]:grid-cols-[21.5rem_minmax(0,1fr)] @min-[54rem]:gap-5">
                {children}
                <div
                    className={cn(
                        'min-w-0 @min-[54rem]:sticky @min-[54rem]:top-17',
                        showing === false && '@max-[54rem]:hidden',
                    )}
                >
                    {preview}
                </div>
            </div>
        </div>
    );
}
