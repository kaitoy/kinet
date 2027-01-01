# MCP Tools for Ticket Links and Attachments

**Issue:** #59 (the two parts PR #74 left open)

## Goal

AI agents see, add and remove ticket links, and see, read and upload attachments, under the rules of the REST API. Watchers, approval decisions, queues, MCP resources and stdio stay out of scope.

## How files travel (decided with the user)

A model writes tool arguments token by token, and `/mcp` accepts at most 2 MiB, so real files do not fit into arguments.

1. **Arguments only:** nothing new to expose, but in practice only small text files.
2. **Upload URL only:** any file, but agents that cannot run commands or reach kinet cannot upload at all.
3. **Both (selected):** `upload_attachment` takes either `text` or `size_bytes`; the latter returns an `upload_url` for `curl -T`.

## Design

- **Links:** `get_ticket` lists them; `add_link` and `remove_link` are sync operations like those of the workbench. Operators and admins only, as the portal does not show links.
- **Reading:** `read_attachment` returns UTF-8 text up to 100 KiB and images up to 3 MiB, recognized by their bytes. Files over 100 KiB are fetched only if declared as `image/*` or `application/octet-stream` (the default without a declared type). Otherwise the error carries the existing 60-second download link.
- **Uploading:** both ways create a normal upload session, so type, size, quota and visibility rules apply before any byte is sent. `PUT /api/v1/attachments/upload?token=…` then cuts the body into parts and completes the session.
- **Token:** a signed JWT with its own audience, bound to one session and user, valid for 10 minutes to start. The user's account, role and tenant are checked again on use. Disconnecting the app does not end a URL already issued.
- **Upload slots:** a file holds one slot of its user and tenant from start to end, so that it cannot lose its turn to its own tenant halfway. The server-wide slot, which limits the parts held in memory, is passed on after every part, so other tenants wait for one part at most. The file then waits up to 90 seconds for its next one.
- **Broken uploads:** the session ends and the agent asks for a new URL; there is no resuming. If only the final step fails, sending the file again finishes the upload. A failed `text` upload ends its session at once.
- **Unused URLs:** their sessions count against the user's and the tenant's limits, so they end shortly after the token (12.5 minutes with the default timeouts) instead of after an hour.
