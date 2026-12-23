A parallax scene is a few flat pictures at different depths that move by different amounts.

1. Split the scene in three to five layers, from the sky to the foreground. Make each one with a transparent
   background, wider than the view by the distance it will travel, so no edge appears.
2. Paint behind what stands in front: the layer below is seen when the one above moves.
3. Keep one light direction, one horizon and one palette across the layers. Distant layers have less contrast.
4. Move layers with `transform` only, by an amount that follows their depth. The nearest moves the most.
5. Load the first view at once and the rest later. Give every picture its size, so the page does not jump.
6. With reduced motion the scene stands still and is still complete.
7. Check in a browser at 1440 and 390 pixels while it moves: no gaps, no cut edges, steady frames.
