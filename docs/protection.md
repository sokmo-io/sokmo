# Protection of a site

Every site on the internet gets visits from programs that look for weak spots and try passwords. Protection lets the web
server turn them away before they reach your app. You find it on the **Protection** tab of a site. It needs
sokmo-agent 0.16.0, which your server installs by itself.

| | What happens |
|---|---|
| **Off** | Nothing is checked. Every site starts here |
| **Watch** | It counts for 7 days what it would refuse, and refuses nobody. Start with this |
| **On** | It refuses |

The numbers come every 5 minutes and are for whole hours. So after Watch, the first hour of On can have requests that were
only counted, and the page says so. When very many requests come at once, with Nginx or Caddy, a number means "at least".

When the agent of your server is too old for the mode you chose, the tab says what is missing. You can still choose Off.

## What it refuses

- **Pages that only scanners ask for**: WordPress pages, secret files such as `/.env`, and database tools. When your app
  has such a page itself, Sokmo sees it in your routes and leaves it alone. If it does not see one, allow that kind of page
  by hand. Secret files can never be allowed.
- **Too many sign-ins** from one visitor. It starts with 5 a minute: 5 at once, then one every 12 seconds.
- **Too many requests** from one visitor to the whole site. It starts with 300 a minute. Pictures, scripts and styles do
  not count, so a page with many files loads as before.
- **Files that are something else than they say**, on PHP sites. See [Files that visitors send](#files-that-visitors-send).

A refused visitor sees a short page, or JSON when the app asked for that. After a limit it says when to try again.

**Limits need Nginx.** On a server with Caddy only the pages of scanners are checked.

**Limits need the visitor's own address.** When your site is behind Cloudflare or another proxy, first say so under
[How visitors arrive](domains.md#a-site-behind-cloudflare-or-another-proxy). Until then the limits stay off, because they
would refuse everybody at once.

## Files that visitors send

Many sites take a photo or a document from anybody. The web server never runs such a file. Protection adds two more checks.
Each has its own switch.

**When a file arrives**, PHP looks at it before your app does. This needs a PHP site. It refuses:

- a PHP script, by the ending of its name
- a photo with PHP code in it
- a file that says it is a photo and is none
- a file that changes how a server works, such as `.htaccess` or `.user.ini`

Your app then sees a failed upload and says so in its own words, such as "The photo failed to upload." With **Watch** the file
goes through and is only counted.

**When somebody opens a file** below `/storage`, a browser runs no scripts in SVG, HTML and XML files, and does not treat them
as a page of your site. Photos, PDF files and videos open as before. This works on every site, and only with **On**. A picture
inside your page never ran scripts, so it looks the same. If your app shows its own interactive HTML files from `/storage`,
turn this switch off.

**Does a page have to take scripts?** Press **Allow** beside the refused file. From then on that page takes them, and the list
says who allowed it, and when. Files that change how a server works are refused there too. With Livewire, all files arrive at
one page of Livewire, so you allow it for all its forms.

**Your app may load a file of its own** before each request, with `auto_prepend_file` in `public/.user.ini`. PHP takes only one,
and yours wins. Files are then not checked when they arrive, and the page says so. Write the name so that it starts from
`public/`, such as `../first.php`. With `current/` in it, a new release that brings the file cannot pass its trial.

**Your site is more important than this check.** When the server cannot write the file that checks uploads, for example on a
full disk, your site goes on without the check. The page says so, and the server tries again every 5 minutes.

This is a second net and not a scanner for viruses. It does not look into Word, Excel, PDF or zip files. It does not see files
that go straight to a bucket, or that your app gets as text inside JSON. It looks at the first 64 MB of a file and for at most
one second. When the check itself fails, the file goes through and counts as "not checked".

## An office with one address

Many people in one office can share one address, and then they share one limit. During Watch, Sokmo notices one address that
signs in on several days and asks whether you know it. Press **Allow** if you do. The list says who allowed what, and when,
and you can take it back.

If you turn Protection on without an answer, the sign-in limit only counts, and the page keeps a button to start it.

## Allow an address or a page

Beside what was refused stands **Allow**. For a limit it offers the addresses that were refused. When over half of the
requests that the limit of the whole site refused asked for one page, and they came from many addresses, it offers that page
instead. This is so with a page that a payment service calls. An allowed page has no limit for anybody.

## When far more than usual is refused

The check stays on, and Sokmo tells your team once, on the channels that hear "Protection of a site". Look at the addresses
on the page: many tries from a few addresses are a program. If they are your visitors, raise the limit or allow them.

## What is kept

Your server keeps what it refused for 14 days, with the address and the page, but never what somebody typed. The panel
keeps only sums for each hour, for 90 days. Of a refused file it keeps the reason, the size and the ending, but not its
name and not what is in it. Addresses are read from the server while you look, and are not saved in the
panel.
