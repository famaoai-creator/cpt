// The site procedures bundled with the extension, by their name in manifest.json. The host
// sends a name and the hash of the source it means; code never comes from outside.
import { submitCard } from './fregi-card.js';

export const PROCEDURES = Object.freeze({ 'fregi-card': submitCard });
