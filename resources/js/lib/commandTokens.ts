/**
 * The parts of a shell command, for its colours. It knows the commands that Sokmo gives to copy, not all
 * of the shell: what it does not know stays plain. The texts of all parts together are the command.
 */
export type CommandPart =
    | 'program'
    | 'option'
    /** A web address, or the server that a command goes to. */
    | 'address'
    /** The long random end of an address, or the body of a key. */
    | 'secret'
    | 'text'
    /** What joins two commands or sends output elsewhere. */
    | 'pipe'
    /** `sudo`: what follows runs as root. */
    | 'root'
    | 'plain';

export interface CommandToken {
    text: string;
    part: CommandPart;
}

const KEY = /^(ssh-ed25519|ssh-rsa|ecdsa-\S+)( +)(\S+)(.*)$/s;
const SPACE = /\s+/y;
const JOIN = /&&|\|\||[|;()]/y;
const REDIRECT = /\d?>>?(?:&\d)?|</y;
const WORD = /(?:'[^']*'|"(?:[^"\\]|\\.)*"|\\.|[^\s|&;<>()'"\\])+/sy;
const SECRET = /[\w-]{24,}$/;
const URL = /^[a-z]+:\/\//;
const SERVER = /^(?:[\w.-]+@[\w.:[\]-]+|\d{1,3}(?:\.\d{1,3}){3})$/;

function address(url: string): CommandToken[] {
    const secret = SECRET.exec(url)?.[0] ?? '';
    const readable = url.slice(0, url.length - secret.length);
    // An address with only a long name has no secret end.
    if (!secret || !/^https?:\/\/[^/]+\//.test(readable)) return [{ text: url, part: 'address' }];
    return [
        { text: readable, part: 'address' },
        { text: secret, part: 'secret' },
    ];
}

export function commandTokens(command: string): CommandToken[] {
    const key = KEY.exec(command);
    if (key) {
        const [, kind, space, body, comment] = key;
        return [
            { text: kind, part: 'program' },
            { text: space, part: 'plain' },
            { text: body, part: 'secret' },
            ...(comment ? [{ text: comment, part: 'plain' as const }] : []),
        ];
    }

    const tokens: CommandToken[] = [];
    let at = 0;
    /** The next word is the name of a program. */
    let starts = true;
    let program = '';
    /** The next word belongs to an option of sudo, such as the name after `-u`. */
    let named = false;
    const take = (pattern: RegExp) => {
        pattern.lastIndex = at;
        const found = pattern.exec(command)?.[0] ?? '';
        at += found.length;
        return found;
    };

    while (at < command.length) {
        const space = take(SPACE);
        if (space) {
            tokens.push({ text: space, part: 'plain' });
            if (space.includes('\n')) starts = true;
            continue;
        }
        const redirect = take(REDIRECT);
        if (redirect) {
            tokens.push({ text: redirect, part: 'pipe' });
            continue;
        }
        const join = take(JOIN);
        if (join) {
            tokens.push({ text: join, part: 'pipe' });
            starts = join !== ')';
            continue;
        }
        const word = take(WORD);
        if (!word) {
            tokens.push({ text: command[at++], part: 'plain' });
            continue;
        }

        const quote = /^(['"])(.*)\1$/s.exec(word);
        const inside = quote?.[2] ?? '';
        if (URL.test(inside)) {
            tokens.push({ text: quote![1], part: 'text' }, ...address(inside), { text: quote![1], part: 'text' });
        } else if (quote && program === 'ssh' && !inside.includes(quote[1])) {
            // What runs on the other server is a command too.
            tokens.push({ text: quote[1], part: 'text' }, ...commandTokens(inside), { text: quote[1], part: 'text' });
        } else if (/^['"]/.test(word)) {
            tokens.push({ text: word, part: 'text' });
        } else if (word.startsWith('-')) {
            const [option] = word.split('=');
            tokens.push({ text: option, part: 'option' });
            if (option !== word) tokens.push({ text: word.slice(option.length), part: 'plain' });
            named = starts && /^-[ug]$/.test(option);
        } else if (URL.test(word)) {
            tokens.push(...address(word));
        } else if (named) {
            tokens.push({ text: word, part: 'plain' });
            named = false;
        } else if (starts && word === 'sudo') {
            tokens.push({ text: word, part: 'root' });
        } else if (starts && !/^\w+=/.test(word)) {
            tokens.push({ text: word, part: 'program' });
            program = word;
            starts = false;
        } else {
            tokens.push({ text: word, part: SERVER.test(word) ? 'address' : 'plain' });
        }
    }
    return tokens;
}

/** Longer than this a piece may break, or it does not fit the narrowest phone. */
const WHOLE = 24;

export interface CommandPiece {
    tokens: CommandToken[];
    /** Stays on one line, so `-fsSL` never loses its dash and a pipe starts the line of what it feeds. */
    whole: boolean;
}

/** The command in pieces, between which a line may break. */
export function commandPieces(command: string): CommandPiece[] {
    const pieces: CommandPiece[] = [];
    let open: CommandToken[] = [];
    /** A joint waits for its program. */
    let joining = false;
    const close = () => {
        if (open.length === 0) return;
        const length = open.reduce((sum, { text }) => sum + text.length, 0);
        pieces.push({ tokens: open, whole: length <= WHOLE });
        open = [];
        joining = false;
    };
    for (const token of commandTokens(command)) {
        const { text, part } = token;
        const blank = /^\s+$/.test(text);
        if (blank && !(joining && text === ' ')) {
            close();
            pieces.push({ tokens: [token], whole: false });
            continue;
        }
        if (part === 'secret' || (part === 'pipe' && !joining)) close();
        if (part === 'pipe' && /^(?:&&|\|\|?)$/.test(text)) joining = true;
        open.push(token);
        if (joining && (part === 'program' || part === 'address' || part === 'text')) joining = false;
        if (part === 'secret') close();
    }
    close();
    return pieces;
}
