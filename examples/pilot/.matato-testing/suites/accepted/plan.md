# HTTP order pilot

Engineering pilot only. This plan does not record MAT-9 human approval.

## Scenario: order.accepted

Start with a new cart created through `POST /carts`. Submit the fixture's
approved payment with `POST /carts/<id>/checkout/approve`. Expect HTTP 201
and `order-accepted`. Read the cart with `GET /carts/<id>`; expect the
accepted order state. Delete only this cart and its order with
`DELETE /carts/<id>`, then verify HTTP 404 on read. Run cleanup even if an
assertion fails.
