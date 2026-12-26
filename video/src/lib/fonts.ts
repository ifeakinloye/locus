/**
 * Loads crisp neo-grotesque web fonts for the film layer (zero serifs!).
 * - Geist: sculptural Swiss neo-grotesque display for headlines, chapter titles, and wordmarks.
 * - Inter: clean neutral sans for captions and interface callouts.
 * - Geist Mono: crisp monospace strictly for literal filenames and machine tokens.
 */
import { loadFont as loadGeist } from "@remotion/google-fonts/Geist";
import { loadFont as loadGeistMono } from "@remotion/google-fonts/GeistMono";
import { loadFont as loadInter } from "@remotion/google-fonts/Inter";

loadGeist("normal", { weights: ["400", "500", "600", "700"], subsets: ["latin"] });
loadInter("normal", { weights: ["400", "500", "600", "700"], subsets: ["latin"] });
loadGeistMono("normal", { weights: ["400", "500", "600"], subsets: ["latin"] });
