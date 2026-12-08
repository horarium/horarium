# Security policy

Horarium records everything a person does on their computer. We treat its security and privacy as the first product requirement.

## Reporting a vulnerability

Please **do not** open a public issue. Use GitHub's private reporting: **Security → Report a vulnerability** on this repository.

Include what you found, how to reproduce it, and the impact as you see it. We aim to acknowledge reports within 3 working days and to agree on a disclosure timeline with you.

## Scope

In scope:

- leaks of activity data off the machine;
- reading the database or the MCP socket from another user account;
- an MCP client getting more access than its permission level grants;
- window titles, URLs or catalog profiles that can execute code, inject markup or steer the model or an agent;
- tampered model weights or updates getting past verification.

The threat model is in [architecture §11](docs/architecture.md#11-security-and-privacy).

## Supported versions

There is no release yet. Once 1.0 ships, the latest minor version receives security fixes.
