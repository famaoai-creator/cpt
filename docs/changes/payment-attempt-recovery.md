# Payment updates check the version read and keep the original route

Previously, a request with a future version could write an older decision over a
concurrent claim. Two requests could reach a payment method even when one later
reported a conflict. All transitions now compare the supplied version with the
row read, then check that version again in the write transaction.

Previously, adding a connector to a manual method could make `check` release an
unknown payment. Each new attempt records `via_connector`. A missing act alone
cannot release a manual attempt or an older attempt without a recorded route.

Update all copies of [cpt-payment](../../projects/payment/README.md) that share a
ledger together. No data conversion is needed. Older binaries reject records
with the new field. Review any prior conflicting attempts against provider
history before retrying. Use `settle` for a confirmed payment and `not_paid`
only after confirming that no payment was made.

Reinstall the [tax-payment kit](../../kits/tax-payment/README.md) to get version 2.
The Japanese request “固定資産税の支払い” now selects the tax setup directly and
shows how to check the browser connection. This preview makes no payment.
