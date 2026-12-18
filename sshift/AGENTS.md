# Python standalone client

- `cli.py` owns argument parsing, process execution, terminal restoration and signals. Direct execution must bypass the PTY when prediction is off.
- `prediction.py` reconciles remote output with local previews. Keep agy layout rules in `agy.py` and character support in `languages.py`.
- Run the root unittest suite with Python 3.11 or later. Cover local and remote dispatch, signal handling, terminal resize and hidden input. Verify the installed wheel from outside the checkout.
