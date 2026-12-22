1. By “Krea2edit legacy”, do you mean the v1 to v1.2 Identity LoRAs on today’s node pack, or the pre-2.0 node pack itself for exact reproduction? The plan assumes the first.

1.2 is legacy and will use the legacy node.
2.0+ will only use its new node. This distinction is important and is paramount to working edit function. 1.2 should be the default choice too.

2. Should the app manage its own ComfyUI install, attach to your existing one, or both? The plan defaults to managed with an external option.

First phase development will treat this as its own isolated comfyui install.

3. Is the Ostris ai-toolkit edit path (for your own trained edit LoRAs) in scope for phase 1 or later?

We will not use Ostris edit.

4. Which GPU(s) and VRAM are you targeting first? This sets the default precision and the speed rows that must feel instant.

Test system is 24GB VRAM RTX 3090 and 64 GB System Ram.

5. Licence for the app itself (MIT/Apache-2.0 like your other repos, or GPL)? And is the working name “Lumen” fine as a placeholder?

GPL v3

6. Should the Krea 2 style-reference LoRA and MOSS colour/depth control count as phase 1, or wait for phase 2?

Defer MOSS Color/Depth, Defer Krea 2 style-reference lora. The first developed modes are T2I for both. Edit for Krea 2. and BBOX T2I for Moss. If any related modes can be fit in here then add them at your discretion.

Additional notes. Work is committed as cicalooo, active gh auth.
