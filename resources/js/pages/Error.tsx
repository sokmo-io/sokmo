import { ActionBar } from '@/components/ActionBar';
import { CopyButton } from '@/components/Actions';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { EmptyArt } from '@/components/illustrations';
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
                body: 'The page you’re looking for doesn’t exist or has moved. Check the address, or go back to the overview.',
            };
        case 403:
            return {
                title: 'You don’t have access to this page',
                body: 'Your role on this team doesn’t allow this. Ask an owner or admin if you need access.',
            };
        case 419:
            return {
                title: 'Session expired',
                body: 'The form was open too long and its session expired. Go back, refresh, and try again.',
            };
        case 429:
            return {
                title: 'Too many requests',
                body: 'Too many requests in a short time. Wait a moment, then try again.',
            };
        case 503:
            return {
                title: 'Down for maintenance',
                body: 'The panel is being updated. It will be back in a moment.',
            };
        default:
            return {
                title: 'Something went wrong',
                body: 'An unexpected error happened on our side and was logged. Try again in a moment.',
            };
    }
}

export default function Error({ status, error, request_id }: ErrorPageProps) {
    const code = status ?? error?.status ?? 500;
    const copy = copyFor(code);

    return (
        <AuthFrame aside={false} panel={false}>
            <div className="flex flex-col items-start gap-5">
                <EmptyArt name={code >= 500 ? 'server-error' : 'not-found'} className="-ml-2" />
                <div className="flex flex-col gap-2">
                    <p aria-hidden="true" className="lbl num">
                        error {code}
                    </p>
                    <h1 className="text-display text-balance">
                        <span className="sr-only">Error {code}: </span>
                        {copy.title}
                    </h1>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">{copy.body}</p>
                </div>
                {request_id && code >= 500 && <RequestId id={request_id} />}
                <ActionBar>
                    <Button href="/" icon="overview">
                        Back to the overview
                    </Button>
                </ActionBar>
            </div>
        </AuthFrame>
    );
}

/** The id of the request that failed, to quote when reporting it: it finds the log line. */
function RequestId({ id }: { id: string }) {
    return (
        <div className="flex w-full flex-col gap-1.5">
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
