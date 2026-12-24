# Managed by Sokmo: {{domain}}. Edits are overwritten when the site changes.
# Installed as /etc/caddy/sites/{{site}}.caddy (imported by /etc/caddy/Caddyfile).
# Caddy gets and renews the HTTPS certificate for each name once its DNS points
# here, and redirects HTTP to HTTPS. The first name is the site's domain; the
# others are its aliases, which serve the same app.
{{addresses}} {
{{arrival}}{{protection}}	encode zstd gzip
	root {{base_dir}}/current/{{public}}

	request_body {
		max_size {{upload}}MB
	}

	# `?` keeps any value the app sets itself.
	header {
		?Strict-Transport-Security "max-age=31536000"
		?Referrer-Policy "strict-origin-when-cross-origin"
		?X-Content-Type-Options "nosniff"
		?X-Frame-Options "SAMEORIGIN"
		-Server
	}

	route {
		# Never served and never run, also when an app lets visitors upload them.
		@dotfile {
			path_regexp /\.
			not path_regexp ^/\.well-known(/[^./][^/]*)*/?$
		}
		respond @dotfile 404
		@php path_regexp (?i)\.(php\d?|phps|pht|phtml|phar)(/|$)
		respond @php 404

		@asset {
			file {path}
			not path */
		}
		file_server @asset

		# The app's one entry answers everything else.
		rewrite * /{{entry}}
		reverse_proxy unix//run/{{site}}-web.sock {
{{arrival_headers}}			transport fastcgi {
{{arrival_variables}}				split .php
				# PHP sees the release and not `current`, so a request never mixes two.
				resolve_root_symlink
			}
			# systemd holds the socket during a restart, so this helps only while
			# the site starts for the first time.
			lb_try_duration 10s
			lb_try_interval 250ms
			# Only while it cannot connect. PHP ends a request that takes too long or
			# too much memory, and the same one again would do the same.
			lb_retry_match expression false
		}
	}
}
{{redirects}}