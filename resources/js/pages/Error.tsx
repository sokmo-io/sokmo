import { CopyButton } from '@/components/Actions';
import { AuthFrame } from '@/components/AuthFrame';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import type { ErrorPageProps } from '@/types/pages';

interface ErrorCopy {
    title: string;
    body: string;
}

function copyFor(status: number): ErrorCopy {
    switch (status) {
        case 404:
            return {
                title: 'Page not found',
                body: 'Check the address in case the page has moved or no longer exists.',
            };
        case 403:
            return {
                title: 'You don’t have access to this page',
                body: 'Ask an owner or admin if you need access to this page.',
            };
        case 419:
            return {
                title: 'Session expired',
                body: 'Go back and refresh the form before trying again.',
            };
        case 429:
            return {
                title: 'Too many requests',
                body: 'Wait a moment before trying again.',
            };
        case 503:
            return {
                title: 'Down for maintenance',
                body: 'The panel will be back once the update finishes.',
            };
        default:
            return {
                title: 'Something went wrong',
                body: 'Please try again in a moment.',
            };
    }
}

export default function Error({ status, error, request_id }: ErrorPageProps) {
    const code = status ?? error?.status ?? 500;
    const copy = copyFor(code);

    return (
        <AuthFrame aside={false} panel={false}>
            <EmptyState
                bare
                level="h1"
                art={code >= 500 ? 'server-error' : 'not-found'}
                title={
                    <>
                        Error {code} · {copy.title}
                    </>
                }
                action={<EmptyStateAction href="/">Back to the overview</EmptyStateAction>}
            >
                {copy.body}
            </EmptyState>
            {request_id && code >= 500 && <RequestId id={request_id} />}
        </AuthFrame>
    );
}

/** The id of the request that failed, to quote when reporting it: it finds the log line. */
function RequestId({ id }: { id: string }) {
    return (
        <div className="flex w-full flex-col gap-1.5 px-4">
            <span className="lbl">Request ID, to quote if you report this</span>
            <div className="flex flex-wrap items-center gap-2">
                <code className="min-w-0 flex-[1_1_200px] rounded-md border border-line bg-panel px-3 py-[7px] font-mono text-[12px] leading-[18px] break-all text-fg">
                    {id}
                </code>
                <CopyButton value={id} label="Copy ID" />
            </div>
        </div>
    );
}
