# Order flow

## Scenario: order.placed

Given an in-stock item and approved payment, submit the order via HTTP. Expect
confirmation and one persisted order.

## Scenario: order.payment-declined

Given an in-stock item and declined payment, submit the order via HTTP. Expect
rejection and no persisted order.
