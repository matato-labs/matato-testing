# Reviewed order guard

Approval source: MAT-9 user conversation. The user message `you are approved`
immediately follows the MAT-9 skill delivery that identifies commit
`97128dc5751c711c7ab8c613002250016b0280ba` and presents the exact plan below.
That delivery's pending plan for suite `reviewed-order-guard` and scenario
`order.duplicate-checkout` is the approved revision.

## Scenario: order.duplicate-checkout

Suite `reviewed-order-guard`; scenario `order.duplicate-checkout`; HTTP only. Start a fresh managed loopback fixture and create one empty cart with `POST /carts` (201 and a new ID). Submit `POST /carts/{id}/checkout/approve` twice. Expect `201 order-accepted` first and `409 already-ordered` second. Verify `GET /carts/{id}` still returns `200 order-accepted`. Delete the cart even after an assertion failure, then verify `404 cart-not-found`. A missing fixture, transport error, or cleanup error is blocked. Side effects: one in-memory cart/order, then deletion; no external calls. Excludes decline (covered by the engineering pilot), concurrency, and retries.
