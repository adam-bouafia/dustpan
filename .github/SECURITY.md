# Security

DustPan deletes files and runs some operations as root, so security reports come first.

## Reporting a problem

Please do not open a public issue for a security problem. Use GitHub's private
vulnerability reporting instead: the Security tab of the repository, then "Report a
vulnerability". If that does not work for you, e-mail adam.bouafia@hotmail.com.

Include the DustPan version (`dustpan --version`), your distribution, what you did and
what happened. A proof of concept helps but is not required.

DustPan has one maintainer, who aims to answer within a week. A fix comes as a new
release, and the changelog credits you unless you prefer not to be named.

## Supported versions

Only the newest release gets security fixes.

## What counts

- DustPan deleting, overwriting or changing anything outside what you confirmed: by
  following a symbolic link, leaving the selected folder or file system, or ignoring an
  exclusion.
- The root helper (`dustpan --helper`, started through pkexec) doing more than its fixed
  list of operations, or accepting an argument it should refuse.
- Another local user influencing what DustPan does as root, for example through
  `/tmp` or `/var/tmp`.
- Data leaving your computer. DustPan sends nothing anywhere apart from the update
  checks described under Privacy in the README.

The rules the code follows are in `docs/safety.md`.
