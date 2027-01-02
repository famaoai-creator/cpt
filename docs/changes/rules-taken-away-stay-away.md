# Rules you took away are asked again, and a shadow rule about rules

For proposals of rules inside [the frame you set](../reference/autonomy.md#rule-frame):

- A proposal that gives back a rule you removed, put back in the shadow or made narrower since you accepted the frame now says `it GIVES BACK what you took away`, and which rule.
- A rule with `decision = "rule"` and `what = ["frame-add"]` can run in the shadow: cpt records that it would have applied a proposal inside the frame, and compares that with your answer in `cpt autonomy digest`. It cannot be made live, and applies nothing.

**What you may need to do:** a frame in `controls/rule-frames/` that you accepted with an earlier build is not used (`cpt does not know which rules you took away since`) until you run `cpt ext accept` once more.
