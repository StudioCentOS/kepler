1. Write one test for the next behaviour, named after what it promises and not after the function.
2. Run it and see it fail for the reason you expect. A test that passes at once proves nothing yet.
3. Write the least code that makes it pass. Run the whole suite of that part, not only the new test.
4. Tidy names and duplication while everything is green. Do not add behaviour in this step.
5. Repeat with the next behaviour.

For a defect the first test is the defect: it fails today, with the input that showed it. Test through the
public surface, with real values. Replace only what is slow or outside the program, such as the network or
the clock. Never weaken, skip or delete a test to make a run green: if the test is wrong, say why.
