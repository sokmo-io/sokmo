import { Card, CardBody, CardHeader } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import type { ServerDetail } from '@/types/models';

/** What a person does when the server answers and refuses Sokmo's key. */
export function KeyRepair({ server, command }: { server: ServerDetail; command: string }) {
    return (
        <Card as="section" tone="attention" aria-labelledby="key-repair-title">
            <CardHeader id="key-repair-title" icon="ssh-key" title="Put Sokmo’s key back" />
            <CardBody className="flex flex-col gap-3 text-[13px] text-fg-muted">
                <p className="max-w-[68ch] [overflow-wrap:anywhere]">
                    {server.name} answers, but it refuses Sokmo’s SSH key. This happens when the key was deleted, or
                    when an old snapshot was put back. Until you repair it, Sokmo can change nothing on this server.
                </p>
                <ol className="flex list-decimal flex-col gap-3 pl-5">
                    <li>
                        Open the console of this server on the website of your provider, and log in as root. Your own
                        SSH may not work now either.
                    </li>
                    <li>
                        Run this command there. It puts back Sokmo’s public key. If it finds another key, it stops and
                        changes nothing.
                        <div className="mt-2 text-fg">
                            <CommandBox value={command} label="Copy command" primary />
                        </div>
                    </li>
                    <li>
                        When you see “Done”, the key is back. Sokmo tries again within 5 minutes. To see it at once,
                        press Check now on the Overview tab.
                    </li>
                </ol>
            </CardBody>
        </Card>
    );
}
