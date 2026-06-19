from flask import Flask

app = Flask(__name__)

# Import routes so they register with the Flask app context
from app import routes
