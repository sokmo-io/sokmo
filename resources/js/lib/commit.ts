import { shortSha } from '@/lib/format';

/** The title of a commit: the first line of its message. The rest belongs in a tooltip or on GitHub. */
export const firstLine = (message: string | null | undefined) => (message ?? '').trim().split('\n', 1)[0].trim();

/** The provider decides both the address and the name of the link. */
export function commitLink(repo: string | null | undefined, sha: string) {
    if (!repo || !/^[\w-]+\/(?!\.{1,2}$)[\w.-]+$/.test(repo) || !/^[\da-f]+$/i.test(sha)) return null;
    return { href: `https://github.com/${repo}/commit/${sha}`, name: `Open ${shortSha(sha)} on GitHub` };
}
