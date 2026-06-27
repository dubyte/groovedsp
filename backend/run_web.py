#!/usr/bin/env python3
import sys
import os

# Ensure the backend directory is in the Python search path
sys.path.append(os.path.dirname(os.path.abspath(__file__)))

from app import app

if __name__ == "__main__":
    from waitress import serve

    serve(app, host="0.0.0.0", port=5000)
