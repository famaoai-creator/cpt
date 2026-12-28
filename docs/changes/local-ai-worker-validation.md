# Local AI worker validation

Previously, duplicate JSON keys could cause the client and a worker to use
different values. A worker could also end a listening session successfully
while its last caption was still provisional.

The client now rejects duplicate keys in requests, capabilities and results.
It rejects unexpected result envelope fields. Both the client and the Apple
adapter fail a session that ends with an unfinished caption.

Worker authors should emit each key once per object and finalize the current
utterance before sending the end marker. Silence still needs only an end marker.

Previously, the CLI passed arbitrary nonempty image input to providers and
only checked the PNG signature on generated output. It now decodes images
within fixed limits before dispatch or publication. Supply complete PNG or
JPEG files for inspection and description, and PNG for generated output.
Keep each dimension at or below 4096 pixels and the file within 8 MiB.
