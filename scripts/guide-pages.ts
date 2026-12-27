/** What `check-guides.mjs` needs to read a page of the website. */

export interface Page {
    html?: string;
    /** Where the website sent the question on to. */
    moved?: string | null;
    /** Why there is no page. */
    problem?: string;
}

/** The page as text, or why there is none, also when it stops in the middle. */
export async function readPage(address: string): Promise<Page> {
    try {
        const answer = await fetch(address, {
            signal: AbortSignal.timeout(20_000),
            headers: { 'user-agent': 'check-guides' },
        });
        if (!answer.ok) return { problem: `HTTP ${answer.status}` };
        return { html: await answer.text(), moved: answer.redirected ? answer.url : null };
    } catch (error) {
        const { message, cause } = error as Error & { cause?: { code?: string } };
        return { problem: cause?.code ?? message };
    }
}

/** Whether an element has this id. Another attribute, or a comment, with the same text is none. */
export function hasHeading(html: string, heading: string): boolean {
    const elements = html.replace(/<!--.*?-->/gs, '').matchAll(/<[a-z][^\s>/]*((?:"[^"]*"|'[^']*'|[^"'>])*)>/gi);
    for (const [, attributes] of elements) {
        for (const [, name, value] of attributes.matchAll(/([^\s=]+)\s*=\s*("[^"]*"|'[^']*'|[^\s"']+)/g)) {
            if (name.toLowerCase() === 'id' && value.replace(/^["']|["']$/g, '') === heading) return true;
        }
    }
    return false;
}
