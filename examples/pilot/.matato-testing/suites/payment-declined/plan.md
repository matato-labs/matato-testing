# HTTP order pilot

Engineering pilot only. This plan does not record MAT-9 human approval.

## Scenario: order.payment-declined

Start with a new cart created through `POST /carts`. Submit the fixture's
declined payment with `POST /carts/<id>/checkout/decline`. Expect HTTP 422
and `payment-declined`. Read the cart with `GET /carts/<id>`; expect the
cart to stay open with no order. This rejection is a pass. Delete only
this cart with `DELETE /carts/<id>`, then verify HTTP 404 on read. Run
cleanup even if an assertion fails.
